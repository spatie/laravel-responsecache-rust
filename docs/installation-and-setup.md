---
title: Installation
weight: 3
---

Requires Rust 1.99 or newer. Install Rust using [rustup](https://rustup.rs/).
The package is private and cannot be published. Add it by local path or a pinned private Git revision:

```toml
[dependencies]
spatie-responsecache = { path = "../laravel-responsecache-rust" }
laravel = { package = "laravel-rust", version = "=0.1.0", default-features = false, features = ["database-sqlite"] }
```

Enable the database or Redis features your application actually uses on `laravel`.
The middleware uses `laravel::cache::store(name)`; it does not create an independent cache.
`memory` is useful for tests but is process-local. Use a shared database or Redis in production.

Configure the named store, its connection, and its application prefix normally. For the database
driver, create the framework cache tables in an application migration using `laravel::cache::tables!()`.
Migration execution is the application's responsibility. All app processes and invalidation jobs
must use the same store, prefix, and response namespace. Do not use failover or read-replica stores.
