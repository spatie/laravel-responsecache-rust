# Cache HTTP responses with configurable profiles

[![Tests](https://img.shields.io/github/actions/workflow/status/spatie/laravel-responsecache-rust/ci.yml?branch=main&style=flat-square)](https://github.com/spatie/laravel-responsecache-rust/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](https://github.com/spatie/laravel-responsecache-rust/blob/main/LICENSE.md)

Cache HTTP responses through framework middleware and named cache stores, with per-user
partitions and CSRF token replacement for session-enabled pages.
Install from Git or a local checkout. The package is not published to crates.io.

## Support us

We invest a lot of resources into creating [best in class open source packages](https://spatie.be/open-source). You can support us by [buying one of our paid products](https://spatie.be/open-source/support-us).

We highly appreciate you sending us a postcard from your hometown, mentioning which of our package(s) you are using. You'll find our address on [our contact page](https://spatie.be/about-us). We publish all received postcards on [our virtual postcard wall](https://spatie.be/open-source/postcards).

## Installation

Requires Rust 1.99 or newer and `laravel-rust =0.1.0`. Use a local path dependency:

```toml
[dependencies]
spatie-laravel-responsecache = { path = "../laravel-responsecache-rust" }
laravel = { package = "laravel-rust", version = "=0.1.0", default-features = false }
```

## Usage

```rust
# use laravel::testing::MakesHttpRequests;
# let directory = tempfile::tempdir()?;
use laravel::{Application, http::Response};
use spatie_responsecache::{CacheResponse, service_provider};

let app = Application::configure()
#   .for_testing(directory.path())
    .with_providers(|providers| {
        providers.add(service_provider());
    })
    .with_routing(|routing, _| {
        routing.routes(|route| {
#           let renders = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            route.get("/", move || async move {
#               let number = renders.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                Response::new("<h1>Blog</h1>").with_header("content-type", "text/html")
#                   .with_header("x-render", number.to_string())
            }).middleware(CacheResponse::new());
        });
    })
    .create();
# tokio::runtime::Runtime::new()?.block_on(async {
# app.get("/").await.assert_ok().assert_see("Blog").assert_header("x-render", "1");
# app.get("/").await.assert_ok().assert_see("Blog").assert_header("x-render", "1");
# app.scope(async || laravel::resolve::<spatie_responsecache::ResponseCache>().await?.clear().await).await
# })?;
# Ok::<(), laravel::Error>(())
```

- The provider registers defaults, a lazy cache service and `responsecache:clear`. It does not install global middleware.
- Select a shared database or Redis store in typed `Config` for multi-process applications. Enable its feature on the framework dependency.
- Resolve `ResponseCache` inside the application context and call `clear().await?` after a content transaction commits. This leaves unrelated entries, rate limits and locks intact.
- Use `ResponseCache::new(store, namespace)` as middleware when a route needs an independent handle.
- Edge-cache headers and purge jobs stay app-owned.

## Cache policy

The default profile caches non-AJAX GET requests with successful or redirect responses and
text or JSON content types. Authenticated users have separate entries; guests share entries.
The default replacer stores a CSRF placeholder and restores the current native session's token
on hits. Stored responses never replay `Set-Cookie`; outer session middleware issues fresh cookies.

Profiles own request and response eligibility. Custom profiles can cache other methods,
content types and status codes. Cookies, session state, private/no-store headers and response
extensions do not impose a second, hidden eligibility policy. Configure exclusions or use
`DoNotCacheResponse` when a route must remain uncached. Put authentication, authorization,
sessions and other work required on hits before the cache middleware.

The default hasher includes the URL, method and profile suffix, not request headers or cookies.
Common tracking query keys are ignored. Supply a custom hasher for content that varies by
language or other headers, and a custom suffix for application-specific partitions. Protect
forwarded headers with the framework's trusted-proxy/host configuration.

Bodies must be bounded and no larger than the configured limit; unknown-length streams and
trailers bypass storage. Only status, headers and body are replayed, not arbitrary response
extensions. Ordinary cache-entry read/decode errors are reported and treated as misses. Other
cache/backend, replacer and body-read errors propagate. Use the same authoritative store and
prefix in all processes; do not use memoized, read-replica or failover
stores for invalidation-sensitive responses. See the [usage guide](docs/usage.md).

## Configuration and hooks

- `service_provider()` registers typed `Config`, environment defaults, a lazy `ResponseCache`, and `responsecache:clear` through package-tools.
- `CacheResponse::new()` resolves that service, including application container overrides, and supports route lifetimes and tags.
- Explicit `ResponseCache` handles support route lifetimes, tags, exclusions, and configurable ignored tracking keys.
- `CacheProfile`, `RequestHasher`, `Replacer`, and `Serializer` are application-owned extension traits.
- `clear()`, `forget(url)`, `forget_urls()`, `forget_request()` and `clear_tags()` invalidate without flushing other application data.
- Native events report hits, misses, and clear success or failure. Optional debug headers use the framework clock.
- Admission counters keep one-off pages out of the cache. Flexible caching serves stale responses during a native background refresh.

Read [configuration and extension points](docs/configuration-and-hooks.md) for provider setup,
environment variables, custom implementations, events, and commands. The short Rust import
remains `spatie_responsecache`.

## Testing

```sh
cargo test --locked --all-targets --all-features
cargo test --locked --doc --all-features
```

See [all quality checks](https://github.com/spatie/laravel-responsecache-rust/blob/main/docs/testing.md). The README and Markdown guides are tested by rustdoc, including setup on hidden `# ` lines.

## Changelog

See [CHANGELOG.md](https://github.com/spatie/laravel-responsecache-rust/blob/main/CHANGELOG.md).

## Contributing

See [CONTRIBUTING.md](https://github.com/spatie/laravel-responsecache-rust/blob/main/CONTRIBUTING.md) and the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).

Using an AI coding agent? Load Apollo's [rust-best-practices skill](https://github.com/apollographql/skills/tree/main/skills/rust-best-practices) when writing or reviewing code in this package.

## Security Vulnerabilities

Report vulnerabilities privately using the instructions in [SECURITY.md](https://github.com/spatie/laravel-responsecache-rust/blob/main/SECURITY.md).

## Credits

- [Freek Van der Herten](https://github.com/freekmurze)
- [All contributors](https://github.com/spatie/laravel-responsecache-rust/graphs/contributors)

## License

The MIT License (MIT). See [LICENSE.md](https://github.com/spatie/laravel-responsecache-rust/blob/main/LICENSE.md).
