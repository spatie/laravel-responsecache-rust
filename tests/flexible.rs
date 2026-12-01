//! Flexible-cache cases adapted from FlexibleResponseCacheTest and MinimumRequestsTest.

use laravel::{Application, http::Response, testing::MakesHttpRequests};
use spatie_responsecache::{Config, DebugHeaders, MinimumRequests, ResponseCache};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

#[tokio::test]
async fn serves_stale_during_one_native_background_refresh_then_expires() {
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered = started.clone();
    let finish = release.clone();
    let count = Arc::new(AtomicUsize::new(0));
    let renders = count.clone();
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(move |routing, _| {
            routing.routes(move |route| {
                route
                    .get("/page", move || async move {
                        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
                        if number == 2 {
                            entered.notify_one();
                            finish.notified().await;
                        }
                        Response::new(format!("render {number}"))
                            .with_header("content-type", "text/html")
                    })
                    .middleware(
                        ResponseCache::new("memory", "flexible")
                            .lifetime(Duration::from_secs(5))
                            .flexible(Duration::from_secs(20)),
                    );
            });
        })
        .create();
    assert_eq!(app.get("/page").await.text(), "render 1");
    assert_eq!(app.get("/page").await.text(), "render 1");
    app.travel(Duration::from_secs(6));
    assert_eq!(app.get("/page").await.text(), "render 1");
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .unwrap();
    assert_eq!(app.get("/page").await.text(), "render 1");
    assert_eq!(renders.load(Ordering::SeqCst), 2);
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if app.get("/page").await.text() == "render 2" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    app.travel(Duration::from_secs(26));
    assert_eq!(app.get("/page").await.text(), "render 3");
}

#[tokio::test]
async fn flexible_caching_respects_admission_and_preserves_uncacheable_responses() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(|routing, _| {
            routing.routes(|route| {
                for (path, private) in [("/public", false), ("/private", true)] {
                    let count = Arc::new(AtomicUsize::new(0));
                    route
                        .get(path, move || async move {
                            let response =
                                Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                                    .with_header("content-type", "text/html");
                            if private {
                                response.with_header("set-cookie", "keep=me")
                            } else {
                                response
                            }
                        })
                        .middleware(ResponseCache::from_config(Config {
                            grace: Some(Duration::from_secs(20)),
                            minimum_requests: MinimumRequests {
                                count: 2,
                                ..MinimumRequests::default()
                            },
                            debug: Some(DebugHeaders::default()),
                            ..Config::default()
                        }));
                }
            });
        })
        .create();
    assert_eq!(app.get("/public").await.text(), "0");
    assert_eq!(app.get("/public").await.text(), "1");
    app.get("/public")
        .await
        .assert_header("x-cache-status", "HIT")
        .assert_see("1");
    for expected in ["0", "1"] {
        let response = app.get("/private").await;
        response.assert_header("set-cookie", "keep=me");
        assert_eq!(response.text(), expected);
    }
    let hit = app.get("/private").await;
    hit.assert_header_missing("set-cookie")
        .assert_header("x-cache-status", "HIT");
    assert_eq!(hit.text(), "1");
}
