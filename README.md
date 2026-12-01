# Cache HTTP responses with configurable profiles

Cache HTTP responses through middleware and named cache stores. Separate entries per user, replace CSRF tokens for session-enabled pages, and customize cache eligibility and invalidation.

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

## Support us

[<img src="https://spatie.be/github-ad-image/laravel-responsecache-rust.jpg" width="419px" />](https://spatie.be/github-ad-click/laravel-responsecache-rust)

We invest a lot of resources into creating [best in class open source packages](https://spatie.be/open-source). You can support us by [buying one of our paid products](https://spatie.be/open-source/support-us).

We highly appreciate you sending us a postcard from your hometown, mentioning which of our package(s) you are using. You'll find our address on [our contact page](https://spatie.be/about-us). We publish all received postcards on [our virtual postcard wall](https://spatie.be/open-source/postcards).

## Documentation

All documentation is available [on our documentation site](https://spatie.be/docs/laravel-responsecache-rust/v1/introduction).

You can install the package with Cargo:

```sh
cargo add spatie-laravel-responsecache
```

## Testing

Create integration applications with `Application::configure().for_testing(...)`. Add scenario settings with `with_env` or `with_envs`; `replace_env` would discard the isolated test defaults.

```sh
cargo test --locked --all-targets --all-features
cargo test --locked --doc --all-features
```

## Changelog

Please see [CHANGELOG](CHANGELOG.md) for more information on what has changed recently.

## Contributing

Please see [CONTRIBUTING](CONTRIBUTING.md) for details.

## Security vulnerabilities

Please review [our security policy](SECURITY.md) on how to report security vulnerabilities.

## Credits

- [Freek Van der Herten](https://github.com/freekmurze)
- [All Contributors](https://github.com/spatie/laravel-responsecache-rust/graphs/contributors)

## License

The MIT License (MIT). Please see [License File](LICENSE.md) for more information.
