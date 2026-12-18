---
title: Installation
weight: 3
---

Requires Rust 1.99 or newer. Install Rust using [rustup](https://rustup.rs/).
Install version 0.1.5 from crates.io:

```toml
[dependencies]
spatie-laravel-responsecache = "0.1.5"
laravel = { package = "laravel-rust", version = ">=0.3.0, <1.0", default-features = false, features = ["database-sqlite"] }
```

Enable the database or Redis features your application actually uses on `laravel`.
The middleware uses `laravel::cache::store(name)`; it does not create an independent cache.
`memory` is useful for tests but is process-local. Use a shared database or Redis in production.

Configure the named store, its connection, and its application prefix normally. For the database
driver, create the framework cache tables in an application migration using `laravel::cache::tables!()`.
Migration execution is the application's responsibility. All app processes and invalidation jobs
must use the same store, prefix, and response namespace. Do not use failover or read-replica stores.

For shared configuration, container overrides, and the clear command, install `service_provider()`
and attach `CacheResponse::new()` to selected routes. Use the native web group for sessions
and CSRF protection; put authorization and other hit-time policies outside the cache.
See [configuration and hooks](configuration-and-hooks.md).
The provider requires `spatie-laravel-package-tools` >=0.1.10, <1.0 and Laravel Rust >=0.3.0, <1.0.
It uses `spatie_responsecache::Config` as its identity so nested package providers remain distinct. The public return type remains `impl ServiceProvider`.
No GitHub token is required to install the dependencies.
Never put credentials in Cargo.toml or Cargo.lock.
