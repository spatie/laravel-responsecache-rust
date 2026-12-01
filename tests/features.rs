//! Cases adapted from the PHP integration, tagging, clear, profile, hasher,
//! minimum-request, replacer and response-header suites.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use laravel::{
    Application,
    http::{Request, Response},
    testing::{MakesConsoleRequests, MakesHttpRequests},
};
use spatie_responsecache::{
    Config, DebugHeaders, DoNotCacheResponse, MinimumRequests, ResponseCache, events::*,
    extensions::*, service_provider,
};

fn application() -> Application {
    configured(Config::default(), |cache| cache)
}

fn configured(
    config: Config,
    customize: impl Fn(ResponseCache) -> ResponseCache + Send + Sync + 'static,
) -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_DEBUG", "false")
        .with_providers(|providers| {
            providers.add(service_provider());
        })
        .with_config(move |app, _| {
            app.set(config);
        })
        .with_routing(move |routing, config| {
            let cache = customize(ResponseCache::from_config(
                config.section::<Config>().clone(),
            ));
            routing.routes(move |route| {
                let count = Arc::new(AtomicUsize::new(0));
                route
                    .get("/{*path}", move || async move {
                        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
                        Response::new(format!("render {number}: TOKEN"))
                            .with_header("content-type", "text/html")
                            .with_header("etag", "original")
                            .with_header("x-render", number.to_string())
                    })
                    .middleware(cache);
            });
        })
        .create()
}

#[laravel::test(app = application)]
async fn hit_miss_and_clear_events_use_the_native_fake(app: Application) {
    let events = laravel::event::fake();
    app.get("/page").await.assert_header("x-render", "1");
    app.travel(Duration::from_secs(13));
    app.get("/page").await.assert_header("x-render", "1");
    events
        .assert_dispatched_times::<CacheMissed>(1)
        .assert_dispatched_where::<ResponseCacheHit>(|event| {
            event.age_seconds == 13 && event.url.ends_with("/page")
        });
    app.command("responsecache:clear")
        .await
        .assert_successful()
        .assert_error_output_contains("Response cache cleared!");
    events
        .assert_dispatched::<ClearingResponseCache>()
        .assert_dispatched::<ClearedResponseCache>()
        .assert_not_dispatched::<ClearingResponseCacheFailed>();
    app.get("/page").await.assert_header("x-render", "2");
}

#[laravel::test(app = application)]
async fn failed_invalidation_emits_failure_not_success(_app: Application) {
    let events = laravel::event::fake();
    assert!(
        ResponseCache::new("missing-store", "public-pages")
            .clear()
            .await
            .is_err()
    );
    events
        .assert_dispatched::<ClearingResponseCache>()
        .assert_dispatched::<ClearingResponseCacheFailed>()
        .assert_not_dispatched::<ClearedResponseCache>();
}

#[laravel::test(app = application)]
async fn url_command_preserves_other_urls_and_all_header_variants(app: Application) {
    app.get("/first").await.assert_header("x-render", "1");
    app.get("/first")
        .header("accept-language", "nl")
        .await
        .assert_header("x-render", "1");
    app.get("/second").await.assert_header("x-render", "2");
    app.command("responsecache:clear --url http://localhost/first")
        .await
        .assert_successful();
    app.get("/second").await.assert_header("x-render", "2");
    app.get("/first").await.assert_header("x-render", "3");
    app.get("/first")
        .header("accept-language", "nl")
        .await
        .assert_header("x-render", "3");
}

#[tokio::test]
async fn tags_invalidate_any_matching_tag_without_flushing_unrelated_entries() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(|routing, _| {
            routing.routes(|route| {
                for (path, tags) in [("/first", vec!["foo", "shared"]), ("/second", vec!["bar"])] {
                    let count = Arc::new(AtomicUsize::new(0));
                    route
                        .get(path, move || async move {
                            Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                                .with_header("content-type", "text/html")
                        })
                        .middleware(ResponseCache::new("memory", "tags").tags(tags));
                }
            });
        })
        .create();
    for path in ["/first", "/second"] {
        assert_eq!(app.get(path).await.text(), "0");
    }
    app.scope(async || {
        laravel::cache::store("memory")
            .unwrap()
            .put("unrelated", 42, Duration::from_secs(60))
            .await
            .unwrap();
        ResponseCache::new("memory", "tags")
            .clear_tags(&[String::from("missing"), String::from("shared")])
            .await
            .unwrap();
        assert_eq!(
            laravel::cache::store("memory")
                .unwrap()
                .get::<i32>("unrelated")
                .await
                .unwrap(),
            Some(42)
        );
    })
    .await;
    assert_eq!(app.get("/first").await.text(), "1");
    assert_eq!(app.get("/second").await.text(), "0");
    app.scope(async || ResponseCache::new("memory", "tags").clear().await.unwrap())
        .await;
    assert_eq!(app.get("/first").await.text(), "2");
    assert_eq!(app.get("/second").await.text(), "1");
}

#[tokio::test]
async fn minimum_requests_use_a_fixed_window_and_cache_the_threshold_response() {
    let app = configured(
        Config {
            minimum_requests: MinimumRequests {
                count: 3,
                lifetime: Duration::from_secs(11),
                store: Some("memory".into()),
            },
            ..Config::default()
        },
        |cache| cache,
    );
    app.get("/page").await.assert_header("x-render", "1");
    app.travel(Duration::from_secs(12));
    app.get("/page").await.assert_header("x-render", "2");
    app.get("/page").await.assert_header("x-render", "3");
    app.get("/page").await.assert_header("x-render", "4");
    app.get("/page").await.assert_header("x-render", "4");
}

#[tokio::test]
async fn diagnostics_use_framework_time_and_do_not_replay_miss_status() {
    let app = configured(
        Config {
            debug: Some(DebugHeaders::default()),
            ..Config::default()
        },
        |cache| cache,
    );
    app.get("/page")
        .await
        .assert_header("x-cache-status", "MISS")
        .assert_header_missing("x-cache-key");
    app.travel(Duration::from_secs(19));
    app.get("/page")
        .await
        .assert_header("x-cache-status", "HIT")
        .assert_header("x-cache-age", "19");
}

#[tokio::test]
async fn explicit_bypass_and_disabled_config_never_populate_cache() {
    let app = configured(
        Config {
            bypass: Some(("x-bypass".parse().unwrap(), "secret".parse().unwrap())),
            ..Config::default()
        },
        |cache| cache,
    );
    for expected in ["1", "2"] {
        app.get("/page")
            .header("x-bypass", "secret")
            .await
            .assert_header("x-render", expected);
    }
    app.get("/page").await.assert_header("x-render", "3");
    app.get("/page").await.assert_header("x-render", "3");
    for expected in ["4", "5"] {
        app.get("/page")
            .header("x-bypass", "secret")
            .await
            .assert_header("x-render", expected);
    }
    let disabled = configured(
        Config {
            enabled: false,
            ..Config::default()
        },
        |cache| cache,
    );
    for expected in ["1", "2"] {
        disabled
            .get("/page")
            .await
            .assert_header("x-render", expected);
    }
}

#[tokio::test]
async fn ignoring_tracking_keys_preserves_nonignored_duplicate_order_and_encoding() {
    let app = configured(Config::default(), |cache| {
        cache.ignore_query_parameter("utm_source")
    });
    app.get("/page?a=1&a=2")
        .await
        .assert_header("x-render", "1");
    app.get("/page?a=1&utm_source=x&a=2")
        .await
        .assert_header("x-render", "1");
    app.get("/page?a=2&a=1")
        .await
        .assert_header("x-render", "2");
    app.get("/page?a=%31&a=2")
        .await
        .assert_header("x-render", "3");
    app.get("/page?utm_source=x&b=2")
        .await
        .assert_header("x-render", "4");
}

#[derive(Debug)]
struct ShortProfile;
impl CacheProfile for ShortProfile {
    fn enabled(&self, request: &Request) -> bool {
        !request.resembles("disabled")
    }
    fn should_cache_request(&self, request: &Request) -> bool {
        !request.resembles("excluded")
    }
    fn lifetime(&self, _: &Request, _: Duration) -> Duration {
        Duration::from_secs(7)
    }
    fn suffix<'a>(
        &'a self,
        _: &'a Request,
    ) -> futures_util::future::BoxFuture<'a, laravel::Result<String>> {
        Box::pin(async { Ok("custom-profile".into()) })
    }
}

#[derive(Debug)]
struct CustomHasher;
impl RequestHasher for CustomHasher {
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String {
        assert_eq!(suffix, "custom-profile");
        format!("custom:{}", DefaultHasher.hash(request, url, suffix))
    }
}

#[tokio::test]
async fn custom_profile_and_hasher_control_admission_duration_and_identity() {
    let app = configured(
        Config {
            debug: Some(DebugHeaders::default()),
            ..Config::default()
        },
        |cache| cache.profile(ShortProfile).hasher(CustomHasher),
    );
    app.get("/page").await.assert_header("x-render", "1");
    app.get("/page").await.assert_header("x-render", "1");
    app.travel(Duration::from_secs(8));
    app.get("/page").await.assert_header("x-render", "2");
    app.get("/excluded").await.assert_header("x-render", "3");
    app.get("/excluded").await.assert_header("x-render", "4");
    app.get("/disabled").await.assert_header("x-render", "5");
    app.get("/disabled").await.assert_header("x-render", "6");
}

#[tokio::test]
async fn custom_profile_can_veto_an_otherwise_cacheable_response() {
    #[derive(Debug)]
    struct RejectResponse;
    impl CacheProfile for RejectResponse {
        fn should_cache_response(&self, _: &Response) -> bool {
            false
        }
    }

    let app = configured(Config::default(), |cache| cache.profile(RejectResponse));
    app.get("/page").await.assert_header("x-render", "1");
    app.get("/page").await.assert_header("x-render", "2");
}

#[derive(Debug)]
struct TokenReplacer;
impl Replacer for TokenReplacer {
    fn prepare(
        &self,
        response: &mut CachedResponse,
        _: Option<&laravel::session::Session>,
    ) -> laravel::Result<()> {
        response.body = std::str::from_utf8(&response.body)?
            .replace("TOKEN", "PLACEHOLDER")
            .into_bytes();
        response
            .headers
            .push(("x-replacer".into(), b"prepared".to_vec()));
        Ok(())
    }
    fn replace(
        &self,
        response: &mut CachedResponse,
        _: Option<&laravel::session::Session>,
    ) -> laravel::Result<()> {
        response.body = std::str::from_utf8(&response.body)?
            .replace("PLACEHOLDER", "FRESH")
            .into_bytes();
        response.status = 202;
        Ok(())
    }
}

#[derive(Debug)]
struct ReverseSerializer;
impl Serializer for ReverseSerializer {
    fn serialize(&self, response: &CachedResponse) -> laravel::Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec(response)?;
        bytes.reverse();
        Ok(bytes)
    }
    fn deserialize(&self, bytes: &[u8]) -> laravel::Result<CachedResponse> {
        let mut bytes = bytes.to_vec();
        bytes.reverse();
        Ok(serde_json::from_slice(&bytes)?)
    }
}

#[tokio::test]
async fn custom_serializer_and_replacer_change_only_the_stored_copy_and_hits() {
    let app = configured(Config::default(), |cache| {
        cache.replacer(TokenReplacer).serializer(ReverseSerializer)
    });
    let first = app.get("/page").await;
    first
        .assert_ok()
        .assert_header("etag", "original")
        .assert_header_missing("x-replacer");
    assert_eq!(first.text(), "render 1: TOKEN");
    let hit = app.get("/page").await;
    hit.assert_status(202)
        .assert_header_missing("etag")
        .assert_header("x-replacer", "prepared");
    assert_eq!(hit.text(), "render 1: FRESH");
    assert_eq!(app.get("/page").await.text(), "render 1: FRESH");
}

#[tokio::test]
async fn unreadable_cached_responses_are_reported_then_replaced_by_a_fresh_response() {
    #[derive(Debug)]
    struct InitiallyUnreadable(AtomicBool);
    impl Serializer for InitiallyUnreadable {
        fn serialize(&self, response: &CachedResponse) -> laravel::Result<Vec<u8>> {
            JsonSerializer.serialize(response)
        }
        fn deserialize(&self, bytes: &[u8]) -> laravel::Result<CachedResponse> {
            if self.0.swap(false, Ordering::SeqCst) {
                return Err(std::io::Error::other("unreadable cached response").into());
            }
            JsonSerializer.deserialize(bytes)
        }
    }

    let app = configured(Config::default(), |cache| {
        cache.serializer(InitiallyUnreadable(AtomicBool::new(true)))
    });
    let first = app.get("/page").await;
    first.assert_ok().assert_nothing_reported();
    assert_eq!(first.text(), "render 1: TOKEN");
    let recovered = app.get("/page").await;
    recovered.assert_ok().assert_reported::<std::io::Error>();
    assert_eq!(recovered.text(), "render 2: TOKEN");
    let hit = app.get("/page").await;
    hit.assert_ok().assert_nothing_reported();
    assert_eq!(hit.text(), "render 2: TOKEN");
}

#[tokio::test]
async fn no_cache_middleware_is_ordered_before_response_cache() {
    let count = Arc::new(AtomicUsize::new(0));
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(move |routing, _| {
            routing.routes(move |route| {
                route
                    .get("/page", move || async move {
                        Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                            .with_header("content-type", "text/html")
                    })
                    .middleware(DoNotCacheResponse)
                    .middleware(ResponseCache::new("memory", "page"));
            });
        })
        .create();
    assert_eq!(app.get("/page").await.text(), "0");
    assert_eq!(app.get("/page").await.text(), "1");
}

#[tokio::test]
async fn provider_reads_environment_and_preserves_application_binding_overrides() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("RESPONSE_CACHE_ENABLED", "false"),
            ("RESPONSE_CACHE_LIFETIME", "43"),
            ("RESPONSE_CACHE_TAG", "global"),
        ])
        .with_providers(|providers| {
            providers.add(service_provider());
        })
        .with_services(|services| {
            services.instance(
                ResponseCache::new("memory", "overridden")
                    .profile(ShortProfile)
                    .hasher(CustomHasher),
            );
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                let count = Arc::new(AtomicUsize::new(0));
                route
                    .get("/page", move || async move {
                        Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                            .with_header("content-type", "text/html")
                    })
                    .middleware(
                        spatie_responsecache::CacheResponse::new()
                            .lifetime(Duration::from_secs(3))
                            .tags(["route"]),
                    );
            });
        })
        .create();
    assert!(!app.config().section::<Config>().enabled);
    assert_eq!(
        app.config().section::<Config>().lifetime,
        Duration::from_secs(43)
    );
    assert_eq!(app.config().section::<Config>().tags, ["global"]);
    assert_eq!(app.get("/page").await.text(), "0");
    assert_eq!(app.get("/page").await.text(), "0");
    app.command("responsecache:clear").await.assert_successful();
    assert_eq!(app.get("/page").await.text(), "1");
    app.travel(Duration::from_secs(4));
    assert_eq!(app.get("/page").await.text(), "2");
    app.command("responsecache:clear --tag route")
        .await
        .assert_successful();
    assert_eq!(app.get("/page").await.text(), "3");
}

#[tokio::test]
async fn overlapping_cache_middleware_counts_each_request_once() {
    let cache = ResponseCache::from_config(Config {
        minimum_requests: MinimumRequests {
            count: 3,
            ..MinimumRequests::default()
        },
        ..Config::default()
    });
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(move |routing, _| {
            routing.routes(move |route| {
                let count = Arc::new(AtomicUsize::new(0));
                route
                    .get("/page", move || async move {
                        Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                            .with_header("content-type", "text/html")
                    })
                    .middleware(cache.clone())
                    .middleware(cache);
            });
        })
        .create();
    assert_eq!(app.get("/page").await.text(), "0");
    assert_eq!(app.get("/page").await.text(), "1");
    assert_eq!(app.get("/page").await.text(), "2");
    assert_eq!(app.get("/page").await.text(), "2");
}

#[tokio::test]
async fn tag_command_uses_final_config_and_rejects_conflicting_selectors() {
    let app = configured(
        Config {
            tags: vec!["global".into()],
            ..Config::default()
        },
        |cache| cache,
    );
    app.get("/page").await.assert_header("x-render", "1");
    app.command("responsecache:clear --tag other")
        .await
        .assert_successful();
    app.get("/page").await.assert_header("x-render", "1");
    app.command("responsecache:clear --tag global")
        .await
        .assert_successful();
    app.get("/page").await.assert_header("x-render", "2");
    app.command("responsecache:clear --tag global --url http://localhost/page")
        .await
        .assert_failed();
    app.get("/page").await.assert_header("x-render", "2");
}

#[derive(Debug)]
struct VariantProfile(Arc<AtomicUsize>);
impl CacheProfile for VariantProfile {
    fn suffix<'a>(
        &'a self,
        _: &'a Request,
    ) -> futures_util::future::BoxFuture<'a, laravel::Result<String>> {
        Box::pin(async { Ok(self.0.load(Ordering::SeqCst).to_string()) })
    }
}

#[tokio::test]
async fn profile_suffixes_partition_identical_requests_and_url_forget_clears_all_variants() {
    let variant = Arc::new(AtomicUsize::new(0));
    let suffix = variant.clone();
    let app = configured(Config::default(), move |cache| {
        cache.profile(VariantProfile(suffix.clone()))
    });
    app.get("/page").await.assert_header("x-render", "1");
    variant.store(1, Ordering::SeqCst);
    app.get("/page").await.assert_header("x-render", "2");
    variant.store(0, Ordering::SeqCst);
    app.get("/page").await.assert_header("x-render", "1");
    app.command("responsecache:clear --url http://localhost/page")
        .await
        .assert_successful();
    app.get("/page").await.assert_header("x-render", "3");
    variant.store(1, Ordering::SeqCst);
    app.get("/page").await.assert_header("x-render", "4");
}
