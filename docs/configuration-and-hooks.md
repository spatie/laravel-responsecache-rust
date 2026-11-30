---
title: Configuration and hooks
weight: 5
---

## Provider and typed configuration

The provider registers defaults and a lazy service, not global middleware. Application config
and container bindings override package defaults through the normal framework lifecycle.

```rust
# use laravel::testing::MakesHttpRequests;
use laravel::{Application, http::Response};
use spatie_responsecache::{CacheResponse, Config, service_provider};

let app = Application::configure()
#   .replace_env(laravel::config::Env::default())
    .with_providers(|providers| {
        providers.add(service_provider());
    })
    .with_config(|config, _| {
        config.set(Config {
            store: "memory".into(),
            namespace: "public-pages".into(),
            ..Config::default()
        });
    })
    .with_routing(|routing, _| {
        routing.routes(|route| {
            route.get("/", || async {
                Response::new("<h1>Blog</h1>").with_header("content-type", "text/html")
            }).middleware(CacheResponse);
        });
    })
    .create();
# tokio::runtime::Runtime::new()?.block_on(async {
# app.get("/").await.assert_ok().assert_see("Blog");
# app.get("/").await.assert_ok().assert_see("Blog");
# });
# Ok::<(), laravel::Error>(())
```

`Config` includes:

- `enabled`, `store`, `namespace`, and `lifetime`.
- `grace` for optional flexible caching and `max_body_bytes` for bounded collection.
- `excluded_paths`, `excluded_query_parameters`, and `excluded_request_headers`.
- `bypass` for an exact typed header/value pair. Its value is omitted from debug output.
- `ignored_query_parameters`. Empty by default; opt in only when a key cannot change output.
- `tags` for global invalidation groups.
- `minimum_requests` with `count`, fixed-window `lifetime`, and optional separate `store`.
- Optional `DebugHeaders` with configurable status, age, time and key names. Keys are exposed
  only when the application's own debug mode is also enabled. Times are Unix seconds.

The provider reads these environment variables during configuration:

- `RESPONSE_CACHE_ENABLED`, default `true`.
- `RESPONSE_CACHE_DRIVER`, default `memory`. Select a shared store in production.
- `RESPONSE_CACHE_NAMESPACE`, default `public-pages`.
- `RESPONSE_CACHE_LIFETIME`, default 604800 seconds.
- `RESPONSE_CACHE_TAG`, optional global tag.
- `RESPONSE_CACHE_MINIMUM_REQUESTS`, default 1.
- `RESPONSE_CACHE_MINIMUM_REQUESTS_LIFETIME`, default 86400 seconds.
- `RESPONSE_CACHE_MINIMUM_REQUESTS_STORE`, optional counter store.
- `CACHE_BYPASS_HEADER_NAME` and `CACHE_BYPASS_HEADER_VALUE`, used together.
- `APP_DEBUG`, which enables default diagnostics.

The native environment validator rejects malformed typed values at startup. No package
operation reads process environment variables at request time.

## Custom policies and representation hooks

Use the traits in `spatie_responsecache::extensions`:

- `CacheProfile` selects requests and responses, enablement, lifetime, and a public variant suffix.
- `RequestHasher` controls request identity. `DefaultHasher` includes the supplied URL, suffix,
  HTTP method, and every header value, with length framing to prevent ambiguous concatenations.
- `Replacer` transforms a stored body copy with `prepare` and restores it on hits with `replace`.
  Replacers run in registration order. Changed bodies lose ETag and Content-Length. The initial
  response keeps its original body and headers. Cookies are never stripped to force eligibility.
- `Serializer` encodes and decodes a typed `CachedResponse` snapshot stored in the framework
  repository. `JsonSerializer` is binary-safe. Preserve all snapshot fields, including the
  representation ID and storage time.

For example, use a short-lived policy on public news routes:

```rust
use std::time::Duration;
use laravel::http::Request;
use spatie_responsecache::{ResponseCache, extensions::CacheProfile};

#[derive(Debug)]
struct NewsProfile;

impl CacheProfile for NewsProfile {
    fn should_cache_request(&self, request: &Request) -> bool {
        !request.resembles("news/drafts/*")
    }

    fn lifetime(&self, _: &Request, _: Duration) -> Duration {
        Duration::from_secs(30)
    }
}

let cache = ResponseCache::new("memory", "news").profile(NewsProfile);
# assert!(format!("{cache:?}").contains("NewsProfile"));
```

Chain `.hasher(...)`, `.replacer(...)`, and `.serializer(...)` on the same handle. To use
custom hooks with `CacheResponse` and the clear command, bind your configured handle:

```rust
use laravel::Application;
use spatie_responsecache::{ResponseCache, service_provider};

let cache = ResponseCache::new("memory", "news");
let app = Application::configure()
#   .replace_env(laravel::config::Env::default())
    .with_providers(|providers| { providers.add(service_provider()); })
    .with_services(move |services| { services.instance(cache.clone()); })
    .create();
# assert!(app.config().get::<spatie_responsecache::Config>().is_some());
```

The middleware and command resolve the same overridden `ResponseCache`. Explicit per-route
handles remain independent of that binding.

Safety checks are not profile options. Authentication, sessions, cookies, partial requests,
unbounded streams and private response headers always bypass caching. `DoNotCacheResponse`
must run before the cache middleware to veto both reads and writes. For a handler veto, return
`Cache-Control: no-store`. Keep all response-changing middleware inside the cache so the
stored representation is the final one; policies that must run on hits belong outside it.

## Events and invalidation commands

Register listeners with native `with_events` or the framework's listener attribute. Events
are `CacheMissed`, `ResponseCacheHit`, `ClearingResponseCache`, `ClearedResponseCache`, and
`ClearingResponseCacheFailed`. Hit payloads include URL, age in seconds, and route/global tags.
Listener failures propagate. Use `laravel::event::fake()` in a `#[laravel::test]` application
to assert dispatches without building another event bus.

With the provider installed, the native command supports:

- `responsecache:clear` to invalidate the configured namespace.
- `responsecache:clear --url https://example.test/posts/42` for all representations of a URL.
- `responsecache:clear --tag posts --tag homepage` for any matching tags.

URL and tag options are mutually exclusive. Backend failures fail the command; it prints
success only after invalidation completes. It never flushes the application's whole store.
