# Cache public HTTP responses safely

[![Tests](https://img.shields.io/github/actions/workflow/status/spatie/laravel-responsecache-rust/ci.yml?branch=main&style=flat-square)](https://github.com/spatie/laravel-responsecache-rust/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](https://github.com/spatie/laravel-responsecache-rust/blob/main/LICENSE.md)

Cache public HTML and feeds through framework middleware and named cache stores.
Install from Git or a local checkout. The package is not published to crates.io.

## Support us

We invest a lot of resources into creating [best in class open source packages](https://spatie.be/open-source). You can support us by [buying one of our paid products](https://spatie.be/open-source/support-us).

We highly appreciate you sending us a postcard from your hometown, mentioning which of our package(s) you are using. You'll find our address on [our contact page](https://spatie.be/about-us). We publish all received postcards on [our virtual postcard wall](https://spatie.be/open-source/postcards).

## Installation

Requires Rust 1.99 or newer and `laravel-rust =0.1.0`. Use a local path dependency:

```toml
[dependencies]
spatie-laravel-responsecache = { path = "../laravel-responsecache-rust" }
```

## Usage

```rust
# use laravel::testing::MakesHttpRequests;
# let directory = tempfile::tempdir()?;
use laravel::{Application, http::Response};
use spatie_responsecache::ResponseCache;

let cache = ResponseCache::new("memory", "public-pages");
let middleware = cache.clone();
let app = Application::configure()
#   .for_testing(directory.path())
    .with_routing(move |routing, _| {
        routing.routes(move |route| {
            route.get("/", || async {
                Response::new("<h1>Blog</h1>").with_header("content-type", "text/html")
            }).middleware(middleware);
        });
    })
    .create();
# tokio::runtime::Runtime::new()?.block_on(async {
# app.get("/").await.assert_ok().assert_see("Blog");
# app.get("/").await.assert_ok().assert_see("Blog");
# app.scope(async || cache.clear().await).await
# })?;
# Ok::<(), laravel::Error>(())
```

Use a shared database or Redis store in a multi-process application. Select it by name
instead of `memory`; enable the corresponding feature on the application's framework dependency.
After a content transaction commits, call `cache.clear().await?` inside the application context.
This invalidates all responses in `public-pages`, including feeds, without flushing unrelated
cache entries, rate limits, or locks. Edge-cache headers and purge jobs stay app-owned.

## Safety contract

Only attach this middleware to explicitly public, stateless routes registered with
`routing.routes`, not the session-enabled `routing.web` group. Keep login, registration,
password reset, search, community, testimonial, and all other forms outside that group.
It bypasses requests with any cookie, authentication, session, body, conditional/range header,
AJAX/Livewire/Inertia header, or `preview`/`ogimage` query key. Authentication middleware must
run before this cache, never inside it.

Responses must be successful, bounded HTML, text, JSON, XML, Atom, or RSS. Session-bearing,
cookie-setting, private, no-store, no-cache, partial, redirect, download, unknown-length streamed,
and extension-bearing responses are not stored. Neither are responses with explicit freshness
headers (`Age`, `Expires`, `max-age`, `s-maxage`), which require downstream age accounting.
The middleware never strips cookies or replaces CSRF tokens. It cannot recognize a manually
embedded secret in otherwise public HTML; public-route selection remains the application's responsibility.

Keys preserve origin including scheme and port, raw path/query including order and duplicate
parameters, and every request header including repeated values. Tracking parameters are not
discarded. This trades some hit rate for avoiding shared responses across different inputs.
Protect forwarded headers with the framework's trusted-proxy/host configuration.

Cache/backend and body-read errors propagate as framework errors. Do not use a memoized,
read-replica, or failover cache for invalidation-sensitive responses; all processes must read
the same authoritative store and prefix. See the [usage guide](docs/usage.md) for configuration.

## Configuration and hooks

- `service_provider()` registers typed `Config`, environment defaults, a lazy `ResponseCache`, and `responsecache:clear` through package-tools.
- `CacheResponse` middleware resolves that service, including application container overrides. Middleware placement remains explicit.
- Explicit `ResponseCache` handles support route lifetimes, tags, exclusions, and opt-in ignored tracking keys.
- `CacheProfile`, `RequestHasher`, `Replacer`, and `Serializer` are application-owned extension traits.
- `clear()`, `forget(absolute_url)`, and `clear_tags()` invalidate without flushing other application data.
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
