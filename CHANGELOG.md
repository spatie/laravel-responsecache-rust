# Changelog

All notable changes to `spatie-laravel-responsecache` will be documented in this file.

## 0.1.5 - Unreleased

- Require Package Tools >=0.1.10, <1.0 and use `Config` as the package identity to keep nested package providers distinct. The public return type remains `impl ServiceProvider`.
- Require Laravel Rust and its HTTP crate >=0.3.0, <1.0 and test 0.3, 0.4 and the latest release.

## 0.1.4 - 2026-12-07

- Update http to 1.6 and sha2 to 0.11.3, preserving lowercase hexadecimal cache keys and request hashes.

## 0.1.2 - Unreleased

- Allow Laravel Rust and package-tools releases below 1.0 while retaining the existing minimum versions.
- Add lowest/latest Laravel Rust compatibility checks and refresh the yanked pin-project-lite lockfile dependency.

## Unreleased

## 0.1.1 - 2026-12-01

- Preserve isolated framework defaults in HTTP, database and flexible-cache tests and executable guides with `for_testing` and additive environment overrides.

## 0.1.0

- Rename the Cargo package, retaining the `spatie_responsecache` library name.
- Add native provider setup, typed configuration, scoped clear commands and events.
- Add profiles, hashers, typed serializers, response replacers, URL and tag invalidation.
- Add admission counters, configurable diagnostics and native flexible caching.
- Let profiles control eligibility, including authenticated users, redirects and custom methods.
- Partition by native user identity and replace session CSRF tokens on cache hits.
- Strip cookies from stored responses while retaining the original response and native session cookies.
- Add per-route middleware lifetimes and tags, explicit suffixes and request-specific invalidation.
- Hash URL, method and suffix by default, with configurable tracking-key exclusions.
- Keep bounded-body collection and stream/trailer bypasses.
- Report ordinary cache-entry read/decode failures and regenerate the response.
- Bound response and generation keys for database `VARCHAR(255)` columns, including prefixed,
  tagged, admission-counter and flexible-cache variants. Start a new v4 key namespace.
- Accept borrowed `String` collections for URL and tag invalidation without conversion.
- Separate provider/command registration from configuration, reuse typed defaults, and avoid
  repeated URL normalization and unnecessary suffix/tag copies without changing stored keys.
- Exercise provider setup, profile policy and invalidation in the executable guides.
