//! HTTP cases ported from upstream profiles, CSRF replacers, middleware and response tests.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use laravel::{
    Application,
    auth::{Auth, UserProvider},
    http::{Request, Response},
    testing::MakesHttpRequests,
};
use spatie_responsecache::{
    CacheResponse, Config, DoNotCacheResponse, ResponseCache, extensions::*, service_provider,
};

#[derive(Clone, laravel::auth::Authenticatable)]
struct User {
    id: u64,
    password: Option<laravel::hash::PasswordHash>,
    remember_token: Option<laravel::auth::RememberToken>,
}

#[derive(Debug)]
struct Users;

impl UserProvider for Users {
    type User = User;
    async fn find(&self, id: &u64) -> laravel::Result<Option<User>> {
        Ok(Some(User {
            id: *id,
            password: None,
            remember_token: None,
        }))
    }
    async fn find_for_login(&self, _: &str) -> laravel::Result<Option<User>> {
        Ok(None)
    }
    async fn update_password(
        &self,
        _: &User,
        _: &laravel::hash::PasswordHash,
    ) -> laravel::Result<()> {
        Ok(())
    }
    async fn update_remember_token(&self, _: &User, _: &str) -> laravel::Result<()> {
        Ok(())
    }
}

fn forms() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| { providers.add(service_provider()); })
        .with_services(|services| { services.instance(Users); })
        .with_auth(|auth, _| { auth.session::<Users>(); })
        .with_routing(|routing, _| {
            routing.web(|route| {
                for (path, flexible) in [("/form", false), ("/flexible-form", true)] {
                    let renders = Arc::new(AtomicUsize::new(0));
                    let mut cache = CacheResponse::new().lifetime(Duration::from_secs(5));
                    if flexible { cache = cache.flexible(Duration::from_secs(30)); }
                    route.get(path, move |request: Request| async move {
                        let token = request.session()?.token();
                        let number = renders.fetch_add(1, Ordering::SeqCst) + 1;
                        Ok::<_, laravel::Error>(Response::new(format!("{token}<meta content=\"{token}\"><input value=\"{token}\">{token}"))
                            .with_header("content-type", "text/html")
                            .with_header("x-render", number.to_string())
                            .with_header("etag", "initial")
                            .with_header("set-cookie", "handler-only=first"))
                    }).middleware(cache);
                }
                route.post("/rotate", |request: Request| async move {
                    request.session()?.regenerate_token()?;
                    Ok::<_, laravel::Error>(request.session()?.token())
                });
                route.post("/submit", || async { "accepted" });
                route.post("/forget-form", |request: Request| async move {
                    let (mut parts, body) = request.into_http().into_parts();
                    parts.method = http::Method::GET;
                    parts.uri = "http://localhost/form".parse()?;
                    parts.extensions.remove::<axum::extract::OriginalUri>();
                    laravel::resolve::<ResponseCache>().await?
                        .forget_request(&Request::from_http(http::Request::from_parts(parts, body)))
                        .await?;
                    Ok::<_, laravel::Error>("forgotten")
                });
                for (path, id) in [("/login/alice", 17), ("/login/bob", 29)] {
                    route.post(path, move |auth: Auth<User>| async move {
                        auth.login(&User { id, password: None, remember_token: None }).await?;
                        Ok::<_, laravel::Error>("logged in")
                    });
                }
            });
        }).create()
}

#[laravel::test(app = forms)]
async fn cached_forms_replace_every_token_and_keep_current_native_session_cookies(
    app: Application,
) {
    for path in ["/form", "/flexible-form"] {
        let first = app.get(path).await;
        first
            .assert_ok()
            .assert_header("x-render", "1")
            .assert_header("etag", "initial");
        let token = first.text().split('<').next().unwrap().to_owned();
        assert_eq!(first.text().matches(&token).count(), 4);
        assert_eq!(first.cookie("handler-only").as_deref(), Some("first"));

        let rotated = app
            .post("/rotate")
            .with_cookies_from(&first)
            .header("sec-fetch-site", "same-origin")
            .await;
        rotated.assert_ok();
        let new_token = rotated.text();
        assert_ne!(token, new_token);
        if path == "/flexible-form" {
            app.travel(Duration::from_secs(6));
        }
        let hit = app.get(path).with_cookies_from(&rotated).await;
        hit.assert_ok()
            .assert_header("x-render", "1")
            .assert_header("x-cache-status", "HIT")
            .assert_header_missing("etag");
        assert!(!hit.text().contains(&token));
        assert_eq!(hit.text().matches(&new_token).count(), 4);
        assert_eq!(hit.cookie("handler-only"), None);
        assert_eq!(
            hit.cookie("XSRF-TOKEN").as_deref(),
            Some(new_token.as_str())
        );

        app.post("/submit")
            .with_cookies_from(&hit)
            .header("sec-fetch-site", "cross-site")
            .form(serde_json::json!({"_token": new_token}))
            .await
            .assert_ok();
        let rejected = app
            .post("/submit")
            .with_cookies_from(&hit)
            .header("sec-fetch-site", "cross-site")
            .form(serde_json::json!({"_token": token}))
            .await;
        // Laravel Rust 0.3 changed CSRF rejection from 419 to 403.
        assert!(matches!(rejected.status().as_u16(), 403 | 419));
    }
}

#[laravel::test(app = forms)]
async fn guest_sessions_share_markup_without_sharing_tokens_and_users_have_separate_entries(
    app: Application,
) {
    let guest = app.get("/form").await;
    let other_guest = app.get("/form").await;
    other_guest
        .assert_header("x-render", "1")
        .assert_header("x-cache-status", "HIT");
    assert_ne!(guest.text(), other_guest.text());
    let alice = app
        .post("/login/alice")
        .header("sec-fetch-site", "same-origin")
        .await;
    let bob = app
        .post("/login/bob")
        .header("sec-fetch-site", "same-origin")
        .await;
    alice.assert_ok();
    bob.assert_ok();
    app.get("/form")
        .with_cookies_from(&alice)
        .await
        .assert_header("x-render", "2");
    app.get("/form")
        .with_cookies_from(&bob)
        .await
        .assert_header("x-render", "3");
    app.get("/form")
        .with_cookies_from(&alice)
        .await
        .assert_header("x-render", "2")
        .assert_header("x-cache-status", "HIT");
    app.get("/form")
        .with_cookies_from(&bob)
        .await
        .assert_header("x-render", "3")
        .assert_header("x-cache-status", "HIT");
    app.get("/form")
        .with_cookies_from(&guest)
        .await
        .assert_header("x-render", "1");

    app.post("/forget-form")
        .with_cookies_from(&alice)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok();
    app.get("/form")
        .with_cookies_from(&alice)
        .await
        .assert_header("x-render", "4");
    app.get("/form")
        .with_cookies_from(&bob)
        .await
        .assert_header("x-render", "3");
    app.get("/form").await.assert_header("x-render", "1");

    laravel::resolve::<ResponseCache>()
        .await
        .unwrap()
        .forget_urls(&[
            String::from("/form"),
            String::from("http://localhost/flexible-form"),
        ])
        .await
        .unwrap();
    app.get("/form")
        .with_cookies_from(&bob)
        .await
        .assert_header("x-render", "5");
    app.get("/form").await.assert_header("x-render", "6");
}

#[tokio::test]
async fn explicit_suffix_overrides_profile_identity_and_tracking_keys_are_ignored() {
    let cache = ResponseCache::new("memory", "suffix");
    let request = |uri: &str, suffix: &str| {
        let mut request = Request::from_http(
            http::Request::builder()
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap(),
        );
        request
            .extensions_mut()
            .insert(CacheNameSuffix(suffix.into()));
        request
    };
    let alice = cache
        .hash_for(&request(
            "http://localhost/page?utm_source=mail&draft=1",
            "alice",
        ))
        .await
        .unwrap();
    assert_eq!(
        alice,
        "c5c7f47940863ebedd04705f0157e2aac6f3ce29ef26b6be751570b51d0c80a5"
    );
    assert_eq!(
        alice,
        cache
            .hash_for(&request("http://localhost/page?draft=1", "alice"))
            .await
            .unwrap()
    );
    assert_ne!(
        alice,
        cache
            .hash_for(&request("http://localhost/page?draft=1", "bob"))
            .await
            .unwrap()
    );
    assert_ne!(
        alice,
        cache
            .hash_for(&request("http://localhost/page?draft=2", "alice"))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn default_profile_accepts_text_json_redirects_and_cookie_setting_responses() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(|routing, _| {
            routing.routes(|route| {
                for (path, status, media, cached) in [
                    ("/redirect", 302, "text/html", true),
                    ("/text", 299, "text/csv", true),
                    ("/json", 200, "application/json", true),
                    ("/json-suffix", 200, "application/ld+json", true),
                    ("/error", 503, "text/html", false),
                    ("/pdf", 200, "application/pdf", false),
                ] {
                    let count = Arc::new(AtomicUsize::new(0));
                    route
                        .get(path, move || async move {
                            let mut response =
                                Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                                    .with_status(status)
                                    .with_header("content-type", media)
                                    .with_header("set-cookie", "handler=one")
                                    .with_header("cache-control", "private, no-store");
                            response.extensions_mut().insert(cached);
                            response
                        })
                        .middleware(ResponseCache::new("memory", "profile-responses"));
                }
            });
        })
        .create();
    for (path, cached) in [
        ("/redirect", true),
        ("/text", true),
        ("/json", true),
        ("/json-suffix", true),
        ("/error", false),
        ("/pdf", false),
    ] {
        let first = app.get(path).await;
        first.assert_header("set-cookie", "handler=one");
        assert_eq!(first.text(), "0");
        let second = app.get(path).await;
        assert_eq!(second.text(), if cached { "0" } else { "1" }, "{path}");
        if cached {
            second.assert_header_missing("set-cookie");
        }
    }
}

#[derive(Debug)]
struct AnyResponse;
impl CacheProfile for AnyResponse {}

#[test]
fn default_response_profile_accepts_exactly_successful_and_redirect_statuses() {
    for status in 100..600 {
        let response = Response::new("body")
            .with_status(status)
            .with_header("content-type", "text/html");
        assert_eq!(
            CacheAllSuccessfulGetRequests.should_cache_response(&response),
            (200..400).contains(&status),
            "status {status}"
        );
    }
}

#[derive(Debug)]
struct LanguageHasher;
impl RequestHasher for LanguageHasher {
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String {
        DefaultHasher.hash(
            request,
            url,
            &format!(
                "{suffix}:{}",
                request.header("accept-language").unwrap_or_default()
            ),
        )
    }
}

#[tokio::test]
async fn custom_profiles_and_hashers_can_cache_non_get_ajax_bodies_and_binary_errors() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(|routing, _| {
            routing.routes(|route| {
                let count = Arc::new(AtomicUsize::new(0));
                route
                    .any("/custom", move || async move {
                        Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                            .with_status(422)
                            .with_header("content-type", "application/octet-stream")
                    })
                    .middleware(
                        ResponseCache::new("memory", "custom")
                            .profile(AnyResponse)
                            .hasher(LanguageHasher),
                    );
            });
        })
        .create();
    for (language, expected) in [("en", "0"), ("nl", "1"), ("en", "0")] {
        let response = app
            .post("/custom")
            .header("x-requested-with", "XMLHttpRequest")
            .header("accept-language", language)
            .body("body is permitted")
            .await;
        response.assert_status(422);
        assert_eq!(response.text(), expected);
    }
    assert_eq!(
        app.get("/custom")
            .header("accept-language", "en")
            .await
            .text(),
        "2"
    );
}

#[tokio::test]
async fn no_cache_middleware_inside_the_cache_vetoes_storage_and_exclusions_are_replaceable() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_routing(|routing, _| {
            routing.routes(|route| {
                for (path, no_cache) in [("/excluded", true), ("/enabled", false)] {
                    let count = Arc::new(AtomicUsize::new(0));
                    let route = route
                        .get(path, move || async move {
                            Response::new(count.fetch_add(1, Ordering::SeqCst).to_string())
                                .with_header("content-type", "text/html")
                        })
                        .middleware(ResponseCache::from_config(Config {
                            excluded_request_headers: Vec::new(),
                            ..Config::default()
                        }));
                    if no_cache {
                        route.middleware(DoNotCacheResponse);
                    }
                }
            });
        })
        .create();
    assert_eq!(app.get("/excluded").await.text(), "0");
    assert_eq!(app.get("/excluded").await.text(), "1");
    assert_eq!(
        app.get("/enabled").header("x-livewire", "1").await.text(),
        "0"
    );
    assert_eq!(
        app.get("/enabled").header("x-livewire", "1").await.text(),
        "0"
    );
}
