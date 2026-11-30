---
title: Usage
weight: 4
---

## Register public routes

Create one cache handle for a set of related pages and feeds. Clones use the same named
framework cache store and namespace. Use `routing.routes` to register a stateless group.
Keep session/auth middleware and forms outside it. Authenticate first when request guards
are in use; middleware inside a cache hit will not run.

```rust
use std::time::Duration;
use spatie_responsecache::ResponseCache;

let cache = ResponseCache::new("database", "blog")
    .lifetime(Duration::from_secs(604_800))
    .max_body_bytes(2 * 1024 * 1024)
    .exclude_path("login")
    .exclude_path("register")
    .exclude_path("password/*")
    .exclude_path("search")
    .exclude_path("community*")
    .exclude_path("newsletter/testimonial")
    .exclude_query_parameter("draft");
# assert!(format!("{cache:?}").contains("database"));
```

Attach `cache.clone()` to a route or `route.middleware(cache.clone()).group(...)`.
The README has an executable application example. Path exclusions use the framework's
`Request::resembles` matching. Query exclusions decode names and detect bracketed parameters;
`preview` and `ogimage` are always excluded by default. An excluded request neither reads nor writes
the cache. A zero lifetime disables both operations.

For a per-response veto return `Cache-Control: no-store`. Do not put per-user information,
forms, or tokens in public responses, even if the request initially had no cookie. Responses
with session extensions or `Set-Cookie` are passed through untouched. The session-enabled
web group always creates a CSRF token and emits a session cookie, so it cannot be shared.
The package does not replace CSRF tokens or remove session cookies. Custom replacers only
run for otherwise eligible public bodies; they cannot enable caching of session routes.

Framework `View` responses carry non-serializable view metadata in their extensions.
For a cacheable public template, render explicitly into a response:

```rust
use laravel::http::Response;

async fn index() -> laravel::Result<Response> {
    Ok(Response::new(laravel::view("posts.index", ()).render()?))
}
# let _ = index;
```

This keeps the real view engine while caching only the rendered HTTP representation.
Session-dependent templates must stay uncached.

## Invalidate after writes

Call `clear` after the database transaction commits, from save/publish actions and scheduled
ad changes. A cache handle constructed separately with the same store and namespace works too.

```rust
# use laravel::Application;
# let directory = tempfile::tempdir()?;
# let app = Application::configure().for_testing(directory.path()).create();
# tokio::runtime::Runtime::new()?.block_on(async {
# app.scope(async || {
use spatie_responsecache::ResponseCache;

ResponseCache::new("memory", "public-pages").clear().await?;
# Ok::<(), laravel::Error>(())
# }).await
# })?;
# Ok::<(), laravel::Error>(())
```

In requests and framework jobs the application context is already active. For external
tools, use `Application::scope`, as the example's test setup does. Failures are returned as
`laravel::Error`; handle or propagate them rather than claim an invalidation succeeded.

Invalidation rotates a random generation in the cache. It never calls `flush` and needs no
tag support. A handler already in flight can finish writing its old generation, but future
requests cannot reach it. Obsolete entries expire using their original TTL. The generation
expires after 30 days; a missing generation gets a new random value, so expired or evicted
generation metadata cannot resurrect old responses. Requests already reading a hit when
`clear` runs may finish returning that hit; this is not a global request barrier.

Use a single authoritative cache backend. A failover store can expose previously invalidated
entries when its primary returns. Read replicas and request memoization can also hide a clear.
Never configure those for this middleware. Use separate namespaces for independent sites,
and the same namespace for all representations that a content change must invalidate.

## Response and key boundaries

The default limit is 2 MiB. Unknown-length streams, bodies with trailers, oversized bodies,
responses with extensions, errors, redirects, 206 responses, and downloads bypass storage.
Eligible responses retain status, every header value, and body bytes. Serialization is binary-safe
through the framework's JSON-backed repository; it does not interpret HTML or UTF-8 body bytes.

Content types are HTML, plain text, JSON, XML, Atom, and RSS, with optional charset parameters.
Explicit freshness directives, `Age`, and `Expires` bypass storage rather than replay incorrect
freshness metadata. Put edge header policy outside this middleware so it runs again on hits,
but never use that policy to strip cookies from a form response.

All raw query parameters and all request headers participate in a length-framed SHA-256 key.
Repeated header values and absent/empty values stay distinct. Query order, duplicates, tracking
parameters, host, scheme, port, and negotiation headers cannot silently collapse together.
The cache cannot infer output dependencies on IP, time, random values, service bindings, or
custom extensions. Only select routes whose output can safely be shared for these keyed inputs.
Use an explicit app namespace change or `clear` when deploying changed representations.

Cloud edge cache control and purge calls are separate application concerns. This package
does not call Cloudflare, enqueue jobs, or register production schedules. Its optional
`responsecache:clear` command invalidates only its own configured namespace, never a whole store.

## Tags and specific URLs

Use `.tags(["posts", "homepage"])` on a route cache handle. `clear_tags(&["posts"]).await?`
invalidates any response carrying that tag, preserving unrelated tags and untagged responses.
Global tags in `Config` are included alongside route tags. `clear()` invalidates every tag
partition in the namespace. Native repositories do not expose tags, so this package rotates
tag generations through the existing repository instead of introducing another cache backend.

`forget("https://example.test/posts/42").await?` invalidates all header and profile-suffix
representations of that exact URL. Use the same scheme, origin, raw query order, and namespace
as incoming requests. Configured ignored query keys are removed from invalidation URLs too.
Use `clear_tags` for groups of URLs rather than wildcard URL scans.

## Flexible caching

```rust
use std::time::Duration;
use spatie_responsecache::ResponseCache;

let cache = ResponseCache::new("memory", "public-pages")
    .lifetime(Duration::from_secs(60))
    .flexible(Duration::from_secs(300));
# assert!(format!("{cache:?}").contains("public-pages"));
```

The response is fresh for 60 seconds, then stale for another 300. During grace, the native
repository returns the old response and refreshes it under its own lock in a framework
background task. Beyond grace, the request waits for a new response. Clear operations also
isolate in-flight refreshes in their old generation. This is process-local background work,
not a durable job. All the ordinary safety checks, hooks and admission rules still apply.
An ineligible synchronous result is returned unchanged and not stored. A rejected background
refresh leaves the old response until expiry and the framework reports the rejected refresh.
