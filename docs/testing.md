---
title: Testing
weight: 5
---

Create integration applications with `Application::configure().for_testing(env!("CARGO_MANIFEST_DIR"))`. It supplies isolated test defaults, including an application key and in-memory sessions and cache. Add scenario settings with `with_env` or `with_envs`, not `replace_env`, which discards those defaults.

Run these checks from the package directory:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
cargo test --locked --doc --all-features
cargo doc --locked --no-deps --all-features
cargo check --locked --no-default-features
```

Set `RUSTDOCFLAGS` to `-D warnings` when running the documentation commands. In POSIX shells, prefix each command with `RUSTDOCFLAGS='-D warnings'`. In PowerShell, first run `$env:RUSTDOCFLAGS = '-D warnings'`.

README.md and all Markdown pages in docs/ participate in rustdoc tests. Setup lines prefixed with `# ` compile and execute but are hidden in rendered rustdoc. Assertions check the examples' results.

Check the minimum supported Rust version:

```sh
rustup toolchain install 1.99.0 --profile minimal
cargo +1.99.0 test --locked --all-targets --all-features
cargo +1.99.0 test --locked --doc --all-features
```

Check security advisories:

```sh
cargo install cargo-audit --locked
cargo audit
```

CI runs stable checks on Linux, macOS and Windows, and the MSRV and audit checks on Linux. An audit requires access to the RustSec advisory database.

Database jobs also run key-length regressions against MySQL 8.4 and MariaDB 11.8 using the
native database cache store and `VARCHAR(255)` primary keys. SQLite runs the same cases with
an explicit length constraint because SQLite does not enforce `VARCHAR` lengths. Cases
include unprefixed and 152-byte-prefixed stores, tags, long custom hashes, admission counters
and stale-refresh metadata and locks.

To run the external database test locally, set `RESPONSE_CACHE_MYSQL_URL` to a disposable
database, using `mysql://` for MySQL or `mariadb://` for MariaDB, then run:

```sh
cargo test --locked --test database_keys -- --include-ignored
```

The test creates and drops uniquely named tables. It is ignored in ordinary local test runs;
the database CI jobs explicitly include it. Never point it at a production database.

Integration tests create real framework applications and disposable SQLite databases. They send
requests through the actual middleware/router, not a simulated request wrapper. They cover guest
caching, expiry, invalidation isolation, native per-user partitions, request key distinctions,
custom response policies and binary replay. Session form tests rotate CSRF tokens, check fresh
and stale hits, and submit through the native CSRF middleware with both valid and old tokens.
They verify guest sessions share markup without sharing tokens and targeted invalidation preserves
other users' entries. They need no production credentials or services.
The hook suite adapts upstream profile, hasher, tagging, command, replacer, minimum-request,
and debug-header cases. It also tests native event fakes and actual container overrides through
HTTP requests. Flexible-cache tests coordinate background refreshes and check fresh, stale,
expired, and ineligible responses. No model or job is owned by this package.
The package and package-tools dependencies are available from crates.io.
Run `cargo package --locked` to verify a registry archive. Publishing and deployments are not part of these checks.
