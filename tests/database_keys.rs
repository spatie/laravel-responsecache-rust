//! Bounded keys through native database stores, including their coordination keys.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use laravel::{
    Application,
    config::{cache::DatabaseStore, database::ConnectionConfig},
    http::{Request, Response},
    testing::MakesHttpRequests,
};
use spatie_responsecache::{
    Config, MinimumRequests, ResponseCache,
    extensions::{DefaultHasher, RequestHasher},
};

#[derive(Debug)]
struct LongHasher;

impl RequestHasher for LongHasher {
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String {
        format!(
            "{}{}",
            DefaultHasher.hash(request, url, suffix),
            "x".repeat(1024)
        )
    }
}

async fn database_keys_fit(connection: ConnectionConfig) {
    for (prefix, tagged) in [
        (String::new(), false),
        ("p".repeat(152), false),
        (String::new(), true),
        ("p".repeat(152), true),
    ] {
        let name = uuid::Uuid::new_v4().simple().to_string();
        let table = format!("cache_{name}");
        let locks = format!("locks_{name}");
        let values_table = table.clone();
        let locks_table = locks.clone();
        let database = connection.clone();
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let entered = started.clone();
        let finish = release.clone();
        let app = Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_config(move |config, _| {
                config.database.default = "keys".into();
                config.database.add_connection("keys", database);
                config.cache.prefix = prefix;
                config.cache.add_store(
                    "database",
                    DatabaseStore::new()
                        .table(values_table)
                        .lock_table(locks_table)
                        .without_pruning(),
                );
            })
            .with_routing(move |routing, _| {
                routing.routes(move |route| {
                    for (path, admission, flexible, long_hash) in [
                        ("/plain", false, false, false),
                        ("/admitted", true, false, false),
                        ("/flexible", false, true, false),
                        ("/long-hash", false, false, true),
                    ] {
                        let mut cache = ResponseCache::from_config(Config {
                            store: "database".into(),
                            namespace: "namespace".repeat(128),
                            lifetime: Duration::from_secs(5),
                            tags: if tagged {
                                (0..16)
                                    .map(|n| format!("tag-{n}-{}", "x".repeat(300)))
                                    .collect()
                            } else {
                                Vec::new()
                            },
                            minimum_requests: MinimumRequests {
                                count: if admission { 2 } else { 1 },
                                ..MinimumRequests::default()
                            },
                            ..Config::default()
                        });
                        if flexible {
                            cache = cache.flexible(Duration::from_secs(30));
                        }
                        if long_hash {
                            cache = cache.hasher(LongHasher);
                        }
                        let count = Arc::new(AtomicUsize::new(0));
                        let started = entered.clone();
                        let release = finish.clone();
                        route
                            .get(path, move || async move {
                                let render = count.fetch_add(1, Ordering::SeqCst) + 1;
                                if flexible && render == 2 {
                                    started.notify_one();
                                    release.notified().await;
                                }
                                Response::new(render.to_string())
                                    .with_header("content-type", "text/html")
                            })
                            .middleware(cache);
                    }
                });
            })
            .create();

        app.scope(async || {
            let db = laravel::db::default_connection().unwrap();
            // SQLite doesn't enforce VARCHAR lengths, so keep the same limit there with CHECK.
            db.schema()
                .create(&table, |blueprint| {
                    blueprint.string("key").primary();
                    blueprint.medium_text("value");
                    blueprint.date_time("expiration").precision(6);
                    blueprint.check(
                        format!("{table}_key_length"),
                        laravel::db::raw!("LENGTH(`key`) <= 255"),
                    );
                })
                .await
                .unwrap();
            db.schema()
                .create(&locks, |blueprint| {
                    blueprint.string("key").primary();
                    blueprint.string("owner");
                    blueprint.date_time("expiration").precision(6);
                    blueprint.check(
                        format!("{locks}_key_length"),
                        laravel::db::raw!("LENGTH(`key`) <= 255"),
                    );
                })
                .await
                .unwrap();
        })
        .await;

        for path in ["/plain", "/long-hash", "/flexible"] {
            let first = app.get(path).await;
            first.assert_ok().assert_nothing_reported();
            assert_eq!(first.text(), "1");
            let hit = app.get(path).await;
            hit.assert_ok().assert_nothing_reported();
            assert_eq!(hit.text(), "1");
        }
        for expected in ["1", "2", "2"] {
            let response = app.get("/admitted").await;
            response.assert_ok().assert_nothing_reported();
            assert_eq!(response.text(), expected);
        }

        app.travel(Duration::from_secs(6));
        let stale = app.get("/flexible").await;
        stale.assert_ok().assert_nothing_reported();
        assert_eq!(stale.text(), "1");
        tokio::time::timeout(Duration::from_secs(10), started.notified())
            .await
            .unwrap();
        app.scope(async || {
            let db = laravel::db::default_connection().unwrap();
            for table in [&table, &locks] {
                let maximum = db
                    .table(table.as_str())
                    .max::<i64>(laravel::db::raw!("LENGTH(`key`)"))
                    .await
                    .unwrap()
                    .unwrap();
                assert!(maximum <= 255, "{table}: {maximum}");
            }
        })
        .await;
        release.notify_one();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let response = app.get("/flexible").await;
                response.assert_ok().assert_nothing_reported();
                if response.text() == "2" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        app.scope(async || {
            let db = laravel::db::default_connection().unwrap();
            for table in [&table, &locks] {
                db.schema().drop(table).await.unwrap();
            }
        })
        .await;
    }
}

#[tokio::test]
async fn sqlite_database_keys_fit_varchar_255_with_prefixes_tags_and_refresh_locks() {
    let directory = tempfile::tempdir().unwrap();
    database_keys_fit(ConnectionConfig::new(format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("keys.sqlite").display()
    )))
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL/MariaDB database; CI runs this with RESPONSE_CACHE_MYSQL_URL"]
async fn mysql_database_keys_fit_varchar_255_with_prefixes_tags_and_refresh_locks() {
    database_keys_fit(ConnectionConfig::new(
        std::env::var("RESPONSE_CACHE_MYSQL_URL")
            .expect("set RESPONSE_CACHE_MYSQL_URL to a disposable database"),
    ))
    .await;
}
