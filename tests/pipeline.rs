//! Real framework HTTP pipelines and SQLite-backed cache behavior.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use axum::body::Body;
use http::{HeaderValue, Method, StatusCode};
use laravel::Application;
use laravel::config::database::ConnectionConfig;
use laravel::http::{Request, Response};
use laravel::testing::MakesHttpRequests;
use spatie_responsecache::ResponseCache;
use tower::ServiceExt;

struct Fixture {
    app: Application,
    cache: ResponseCache,
    renders: Arc<AtomicUsize>,
    _directory: tempfile::TempDir,
}

impl Fixture {
    async fn new(cache: ResponseCache) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("cache.sqlite");
        let renders = Arc::new(AtomicUsize::new(0));
        let count = renders.clone();
        let middleware = cache.clone();
        let app = Application::configure()
            .for_testing(directory.path())
            .with_config(move |config, _| {
                config.database.default = "sqlite".into();
                config.database.add_connection(
                    "sqlite",
                    ConnectionConfig::sqlite(
                        laravel::db::sqlx::sqlite::SqliteConnectOptions::new()
                            .filename(&database)
                            .create_if_missing(true),
                    ),
                );
                config.cache.default = "database".into();
                config.cache.prefix = "test:".into();
            })
            .with_routing(move |routing, _| {
                routing.routes(move |route| {
                    route
                        .any("/{*path}", move |request: Request| async move {
                            let number = count.fetch_add(1, Ordering::SeqCst) + 1;
                            let body = format!("render {number}: {}", request.full_url());
                            let case = url::form_urlencoded::parse(
                                request.uri().query().unwrap_or_default().as_bytes(),
                            )
                            .find(|(key, _)| key == "case")
                            .map(|(_, value)| value.into_owned())
                            .unwrap_or_default();
                            let mut response =
                                Response::new(body).with_header("content-type", "text/html");
                            match case.as_str() {
                                "cookie" => {
                                    response
                                        .headers_mut()
                                        .append("set-cookie", "secret=alice".parse().unwrap());
                                }
                                "private" => {
                                    response
                                        .headers_mut()
                                        .append("cache-control", "public".parse().unwrap());
                                    response.headers_mut().append(
                                        "cache-control",
                                        "PRIVATE=\"x-user\"".parse().unwrap(),
                                    );
                                }
                                "no-store" => {
                                    response = response.with_header("cache-control", "no-store");
                                }
                                "no-cache" => {
                                    response = response.with_header("cache-control", "no-cache");
                                }
                                "expired" => {
                                    response = response.with_header("cache-control", "max-age=0");
                                }
                                "vary" => {
                                    response
                                        .headers_mut()
                                        .append("vary", "accept".parse().unwrap());
                                    response.headers_mut().append("vary", "*".parse().unwrap());
                                }
                                "csrf" => {
                                    response =
                                        response.with_header("x-csrf-token", "token-for-alice");
                                }
                                "attachment" => {
                                    response =
                                        response.with_header("content-disposition", "attachment");
                                }
                                "redirect" => {
                                    response =
                                        response.with_status(302).with_header("location", "/other");
                                }
                                "partial" => {
                                    response = response.with_status(206);
                                }
                                "error" => {
                                    response = response.with_status(503);
                                }
                                "image" => {
                                    response = response.with_header("content-type", "image/png");
                                }
                                "extension" => {
                                    response.extensions_mut().insert(17_u32);
                                }
                                "stream" => {
                                    response =
                                        Response::from_http(http::Response::new(
                                            Body::from_stream(futures_util::stream::iter([Ok::<
                                                _,
                                                std::io::Error,
                                            >(
                                                format!("stream {number}"),
                                            )])),
                                        ))
                                        .with_header("content-type", "text/html");
                                }
                                _ => {}
                            }
                            response.with_header("x-render", number.to_string())
                        })
                        .middleware(middleware);
                });
                routing.web(|route| {
                    route
                        .get("/session/form", |request: Request| async move {
                            Response::new(format!(
                                "<form>{}</form>",
                                request.session().unwrap().token()
                            ))
                            .with_header("content-type", "text/html")
                        })
                        .middleware(ResponseCache::new("database", "blog"));
                });
            })
            .create();
        app.scope(async || {
            laravel::db::default_connection()
                .unwrap()
                .schema()
                .create("cache", |table| {
                    table.string("key").primary();
                    table.medium_text("value");
                    table.timestamp("expiration").index();
                })
                .await
                .unwrap();
            laravel::db::default_connection()
                .unwrap()
                .schema()
                .create("cache_locks", |table| {
                    table.string("key").primary();
                    table.string("owner");
                    table.timestamp("expiration").index();
                })
                .await
                .unwrap();
        })
        .await;
        Self {
            app,
            cache,
            renders,
            _directory: directory,
        }
    }
}

#[tokio::test]
async fn caches_guest_html_and_expires_on_the_framework_clock() {
    let f = Fixture::new(ResponseCache::new("database", "blog").lifetime(Duration::from_secs(53)))
        .await;
    let first = f.app.get("/page").await;
    first.assert_ok().assert_header("x-render", "1");
    assert_eq!(f.app.get("/page").await.text(), first.text());
    assert_eq!(f.renders.load(Ordering::SeqCst), 1);
    f.app.travel(Duration::from_secs(54));
    f.app.get("/page").await.assert_header("x-render", "2");
}

#[tokio::test]
async fn clear_preserves_coordination_metadata_and_other_namespaces() {
    let f = Fixture::new(ResponseCache::new("database", "blog")).await;
    f.app.get("/page").await.assert_header("x-render", "1");
    f.app.get("/page").await.assert_header("x-render", "1");
    f.app
        .scope(async || {
            ResponseCache::new("database", "independent")
                .clear()
                .await
                .unwrap();
        })
        .await;
    f.app.get("/page").await.assert_header("x-render", "1");
    f.app
        .scope(async || {
            let cache = laravel::cache::store("database").unwrap();
            cache
                .put(
                    "og-image:42",
                    vec![0xd2_u8, 0, 0xff, 10],
                    Duration::from_secs(300),
                )
                .await
                .unwrap();
            cache
                .put("another:namespace", "keep", Duration::from_secs(300))
                .await
                .unwrap();
            let lock = cache.lock("unique-job:42", Duration::from_secs(300));
            assert!(lock.acquire().await.unwrap());
            let limit = laravel::rate_limit::Limit::per(1, Duration::from_secs(300));
            laravel::rate_limit::hit("testimonial:alice", limit)
                .await
                .unwrap();
            f.cache.clear().await.unwrap();
            assert_eq!(
                cache.get::<Vec<u8>>("og-image:42").await.unwrap(),
                Some(vec![0xd2, 0, 0xff, 10])
            );
            assert_eq!(
                cache
                    .get::<String>("another:namespace")
                    .await
                    .unwrap()
                    .as_deref(),
                Some("keep")
            );
            assert!(
                !cache
                    .lock("unique-job:42", Duration::from_secs(300))
                    .acquire()
                    .await
                    .unwrap()
            );
            assert!(
                laravel::rate_limit::check("testimonial:alice", limit)
                    .await
                    .unwrap()
                    .is_err()
            );
            assert!(lock.release().await.unwrap());
        })
        .await;
    f.app.get("/page").await.assert_header("x-render", "2");
    f.app.get("/page").await.assert_header("x-render", "2");
}

#[tokio::test]
async fn configured_exclusions_and_default_ajax_bypass_reads_and_writes() {
    let f = Fixture::new(
        ResponseCache::new("database", "blog")
            .exclude_query_parameter("ogimage")
            .exclude_query_parameter("preview"),
    )
    .await;
    let public = f.app.get("/page").await.text();
    for (header, value) in [
        ("x-requested-with", "XMLHttpRequest"),
        ("x-inertia", "true"),
        ("x-livewire", "1"),
        ("x-livewire-navigate", ""),
    ] {
        let first = f.app.get("/page").header(header, value).await;
        let second = f.app.get("/page").header(header, value).await;
        first.assert_ok();
        second.assert_ok();
        assert_ne!(
            first.header("x-render"),
            second.header("x-render"),
            "{header}"
        );
    }
    for query in [
        "ogimage",
        "ogimage=secret",
        "og%69mage=secret",
        "preview[x]=1",
        "preview=",
        "preview=1&preview=2",
    ] {
        let uri = format!("/page?{query}");
        let first = f.app.get(&uri).await;
        let second = f.app.get(&uri).await;
        assert_ne!(
            first.header("x-render"),
            second.header("x-render"),
            "{query}"
        );
    }
    assert_eq!(f.app.get("/page").await.text(), public);
}

#[tokio::test]
async fn default_profile_bypasses_non_gets_but_does_not_partition_get_bodies() {
    let f = Fixture::new(ResponseCache::new("database", "blog")).await;
    for method in [Method::POST, Method::PUT, Method::DELETE, Method::HEAD] {
        let first = f.app.request(method.clone(), "/page").await;
        let second = f.app.request(method, "/page").await;
        assert_ne!(first.header("x-render"), second.header("x-render"));
    }
    let first = f.app.get("/page").body("left").await;
    let second = f.app.get("/page").body("left").await;
    assert_eq!(first.header("x-render"), second.header("x-render"));
}

#[tokio::test]
async fn default_profile_rejects_errors_and_images_and_streams_are_not_buffered() {
    let f = Fixture::new(ResponseCache::new("database", "blog")).await;
    for case in ["error", "image", "stream"] {
        let uri = format!("/page?case={case}");
        let first = f.app.get(&uri).await;
        let second = f.app.get(&uri).await;
        assert_ne!(
            first.header("x-render"),
            second.header("x-render"),
            "{case}"
        );
        assert_eq!(first.status(), second.status(), "{case}");
        if case == "stream" {
            assert!(first.text().starts_with("stream "));
        }
    }
    f.app.get("/page").await.assert_ok();
    let count = f.renders.load(Ordering::SeqCst);
    f.app.get("/page").await.assert_ok();
    assert_eq!(f.renders.load(Ordering::SeqCst), count);
}

#[tokio::test]
async fn distinguishes_urls_but_ignores_default_tracking_parameters_and_headers() {
    let f = Fixture::new(ResponseCache::new("database", "blog")).await;
    let uris = [
        "https://localhost/page?a=12&b=3",
        "http://localhost/page?a=12&b=3",
        "https://localhost:8443/page?a=12&b=3",
        "https://other.test/page?a=12&b=3",
        "https://localhost/page?a=1&b=23",
        "https://localhost/page?b=3&a=12",
        "https://localhost/page?a=12&a=3",
        "https://localhost/page?a=3&a=12",
    ];
    for (index, uri) in uris.iter().enumerate() {
        let expected = (index + 1).to_string();
        f.app
            .get(uri)
            .await
            .assert_ok()
            .assert_header("x-render", &expected);
        f.app.get(uri).await.assert_header("x-render", &expected);
    }
    for uri in [
        "https://localhost/page?a=12&b=3&utm_source=left",
        "https://localhost/page?a=12&b=3&utm_source=right",
    ] {
        f.app.get(uri).await.assert_header("x-render", "1");
    }
    f.app.get("/page").await.assert_header("x-render", "9");
    for (name, value) in [
        ("accept", "text/html"),
        ("accept", "application/json"),
        ("accept-language", "nl-BE"),
        ("accept-language", "en"),
        ("x-custom-variant", "a"),
        ("x-custom-variant", "ab"),
    ]
    .iter()
    {
        f.app
            .get("/page")
            .header(name, value)
            .await
            .assert_header("x-render", "9");
        f.app
            .get("/page")
            .header(name, value)
            .await
            .assert_header("x-render", "9");
    }
}

#[tokio::test]
async fn form_path_exclusions_and_custom_preview_parameters_bypass_both_directions() {
    let f = Fixture::new(
        ResponseCache::new("database", "blog")
            .exclude_path("login")
            .exclude_path("password/*")
            .exclude_query_parameter("draft"),
    )
    .await;
    for uri in ["/login", "/password/reset", "/page?draft=secret"] {
        let first = f.app.get(uri).await;
        let second = f.app.get(uri).await;
        assert_ne!(first.header("x-render"), second.header("x-render"));
    }
}

#[tokio::test]
async fn cached_session_forms_receive_the_current_token_and_native_cookies() {
    let f = Fixture::new(ResponseCache::new("database", "blog")).await;
    let first = f.app.get("/session/form").await;
    let second = f.app.get("/session/form").await;
    first.assert_ok().assert_header_present("set-cookie");
    second.assert_ok().assert_header_present("set-cookie");
    assert_ne!(first.text(), second.text());
}

#[derive(Clone, laravel::auth::Authenticatable)]
struct User {
    id: u64,
    password: Option<laravel::hash::PasswordHash>,
    remember_token: Option<laravel::auth::RememberToken>,
}

#[tokio::test]
async fn authenticated_requests_reuse_their_partition_without_reading_guest_entries() {
    let f = Fixture::new(ResponseCache::new("database", "blog")).await;
    let public = f.app.get("/page").await.text();
    let user = User {
        id: 17,
        password: None,
        remember_token: None,
    };
    let first = f.app.get("/page").acting_as(&user).await;
    let second = f.app.get("/page").acting_as(&user).await;
    first.assert_ok();
    second.assert_ok();
    assert_eq!(first.header("x-render"), second.header("x-render"));
    let other = User {
        id: 18,
        ..user.clone()
    };
    let third = f.app.get("/page").acting_as(&other).await;
    assert_ne!(first.header("x-render"), third.header("x-render"));
    assert_eq!(
        f.app
            .get("/page")
            .acting_as(&other)
            .await
            .header("x-render"),
        third.header("x-render")
    );
    assert_eq!(f.app.get("/page").await.text(), public);
}

#[tokio::test]
async fn replays_binary_feed_status_and_repeated_headers_through_the_real_router() {
    #[derive(Debug)]
    struct FeedProfile;
    impl spatie_responsecache::extensions::CacheProfile for FeedProfile {}
    let directory = tempfile::tempdir().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let renders = count.clone();
    let app = Application::configure()
        .for_testing(directory.path())
        .with_routing(move |routing, _| {
            routing.routes(move |route| {
                route
                    .get("/feed", move || async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        let mut response =
                            Response::from_http(http::Response::new(Body::from(vec![
                                0xd2, 0, 0xff, 10,
                            ])))
                            .with_status(203)
                            .with_header("content-type", "application/atom+xml; charset=utf-8");
                        response
                            .headers_mut()
                            .append("x-values", HeaderValue::from_static("left"));
                        response
                            .headers_mut()
                            .append("x-values", HeaderValue::from_static("right"));
                        response
                            .headers_mut()
                            .append("x-binary", HeaderValue::from_bytes(&[0x80, 0xff]).unwrap());
                        response
                    })
                    .middleware(
                        ResponseCache::new("memory", "feeds")
                            .profile(FeedProfile)
                            .max_body_bytes(4),
                    );
            });
        })
        .create();
    app.boot().await.unwrap();
    let router = app.into_router();
    for _ in 0..2 {
        let response = router
            .clone()
            .oneshot(
                http::Request::get("http://localhost/feed")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NON_AUTHORITATIVE_INFORMATION);
        assert_eq!(
            response
                .headers()
                .get_all("x-values")
                .iter()
                .map(|value| value.as_bytes())
                .collect::<Vec<_>>(),
            [b"left".as_slice(), b"right".as_slice()]
        );
        assert_eq!(response.headers()["x-binary"].as_bytes(), &[0x80, 0xff]);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 100)
                .await
                .unwrap()
                .as_ref(),
            &[0xd2, 0, 0xff, 10]
        );
    }
    assert_eq!(renders.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn clear_during_render_cannot_repopulate_the_new_generation() {
    let directory = tempfile::tempdir().unwrap();
    let cache = ResponseCache::new("memory", "race");
    let middleware = cache.clone();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered = started.clone();
    let finish = release.clone();
    let app = Application::configure()
        .for_testing(directory.path())
        .with_routing(move |routing, _| {
            let renders = Arc::new(AtomicUsize::new(0));
            routing.routes(move |route| {
                route
                    .get("/page", move || async move {
                        let number = renders.fetch_add(1, Ordering::SeqCst) + 1;
                        if number == 1 {
                            entered.notify_one();
                            finish.notified().await;
                        }
                        Response::new(format!("render {number}"))
                            .with_header("content-type", "text/html")
                    })
                    .middleware(middleware);
            });
        })
        .create();
    let (first, ()) = tokio::join!(async { app.get("/page").await }, async {
        started.notified().await;
        app.scope(async || cache.clear().await.unwrap()).await;
        release.notify_one();
    });
    first.assert_ok().assert_see("render 1");
    app.get("/page").await.assert_ok().assert_see("render 2");
    app.get("/page").await.assert_ok().assert_see("render 2");
}

#[tokio::test]
async fn expired_generation_metadata_does_not_resurrect_unexpired_responses() {
    let f = Fixture::new(
        ResponseCache::new("database", "blog").lifetime(Duration::from_secs(60 * 24 * 60 * 60)),
    )
    .await;
    f.app.get("/page").await.assert_header("x-render", "1");
    f.app.travel(Duration::from_secs(31 * 24 * 60 * 60));
    f.app.get("/page").await.assert_header("x-render", "2");
    f.app.get("/page").await.assert_header("x-render", "2");
}

#[tokio::test]
async fn zero_lifetime_and_oversized_bodies_bypass_storage() {
    for policy in [
        ResponseCache::new("database", "blog").lifetime(Duration::ZERO),
        ResponseCache::new("database", "blog").max_body_bytes(1),
    ] {
        let f = Fixture::new(policy).await;
        f.app
            .get("/page")
            .await
            .assert_ok()
            .assert_header("x-render", "1");
        f.app
            .get("/page")
            .await
            .assert_ok()
            .assert_header("x-render", "2");
    }
}

#[tokio::test]
async fn caches_real_minijinja_template_rendering_without_session_or_view_extensions() {
    let directory = tempfile::tempdir().unwrap();
    let views = directory.path().join("resources/views");
    std::fs::create_dir_all(&views).unwrap();
    std::fs::write(views.join("post.html"), "<h1>{{ title }}</h1>").unwrap();
    let cache = ResponseCache::new("memory", "views");
    let middleware = cache.clone();
    let app = Application::configure()
        .for_testing(directory.path())
        .with_routing(move |routing, _| {
            routing.routes(move |route| {
                route
                    .get("/post", || async {
                        Ok::<_, laravel::Error>(Response::new(
                            laravel::view(
                                "post",
                                laravel::view::data! { title => "First <draft>" },
                            )
                            .render()?,
                        ))
                    })
                    .middleware(middleware);
            });
        })
        .create();
    app.get("/post")
        .await
        .assert_ok()
        .assert_see_html("<h1>First &lt;draft&gt;</h1>");
    std::fs::write(views.join("post.html"), "<h2>Changed</h2>").unwrap();
    app.get("/post")
        .await
        .assert_ok()
        .assert_see_html("<h1>First &lt;draft&gt;</h1>");
    app.scope(async || ResponseCache::new("memory", "other").clear().await.unwrap())
        .await;
    app.get("/post")
        .await
        .assert_see_html("<h1>First &lt;draft&gt;</h1>");
    app.scope(async || cache.clear().await.unwrap()).await;
    app.get("/post")
        .await
        .assert_ok()
        .assert_see_html("<h2>Changed</h2>");
}
