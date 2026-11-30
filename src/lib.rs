#![doc = include_str!("../README.md")]

use std::time::Duration;

use axum::body::{Body, HttpBody};
use http::{HeaderName, HeaderValue, Method, StatusCode, Version, header};
use http_body_util::BodyExt;
use laravel::cache::Repository;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::session::Session;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Server-side cache for explicitly public, stateless routes.
///
/// Clones share the named framework store and invalidation namespace. Store operations
/// require an application context. Errors propagate rather than serve potentially stale data.
#[derive(Clone, Debug)]
#[must_use]
pub struct ResponseCache {
    store: String,
    namespace: String,
    lifetime: Duration,
    max_body_bytes: usize,
    excluded_paths: Vec<String>,
    excluded_query_parameters: Vec<String>,
}

impl ResponseCache {
    /// Select a configured framework cache store and an application-specific namespace.
    ///
    /// Defaults to seven days and a 2 MiB body limit. Register only on routes whose
    /// output is public; never place session or authentication middleware inside it.
    pub fn new(store: impl Into<String>, namespace: &str) -> Self {
        Self {
            store: store.into(),
            namespace: format!(
                "responsecache:v1:{:x}",
                Sha256::digest(namespace.as_bytes())
            ),
            lifetime: Duration::from_secs(7 * 24 * 60 * 60),
            max_body_bytes: 2 * 1024 * 1024,
            excluded_paths: Vec::new(),
            excluded_query_parameters: vec!["ogimage".into(), "preview".into()],
        }
    }

    /// Set the response TTL. Zero bypasses both reads and writes.
    pub fn lifetime(mut self, lifetime: Duration) -> Self {
        self.lifetime = lifetime;
        self
    }

    /// Set the largest cacheable body. Unknown-length streams always bypass caching.
    pub fn max_body_bytes(mut self, bytes: usize) -> Self {
        self.max_body_bytes = bytes;
        self
    }

    /// Exclude a framework path pattern, such as `login` or `password/*`.
    pub fn exclude_path(mut self, pattern: impl Into<String>) -> Self {
        self.excluded_paths.push(pattern.into());
        self
    }

    /// Bypass any request containing this decoded query key, including bracketed forms.
    pub fn exclude_query_parameter(mut self, name: impl Into<String>) -> Self {
        self.excluded_query_parameters.push(name.into());
        self
    }

    fn generation_key(&self) -> String {
        format!("{}:generation", self.namespace)
    }

    async fn generation(&self, store: &Repository) -> laravel::Result<String> {
        for _ in 0..3 {
            if let Some(generation) = store.get(&self.generation_key()).await? {
                return Ok(generation);
            }
            store
                .add(
                    &self.generation_key(),
                    Uuid::new_v4().to_string(),
                    GENERATION_TTL,
                )
                .await?;
        }
        Err(laravel::Error::msg(
            "response cache generation could not be initialized",
        ))
    }

    /// Invalidate this namespace without flushing unrelated cache values or locks.
    ///
    /// Call after committing content changes, and from scheduled invalidation jobs.
    /// In-flight handlers can only populate their old generation; old entries expire normally.
    /// A missing/expired generation is always initialized randomly, never reused.
    ///
    /// # Errors
    /// Returns framework store/configuration errors. Requires an application context.
    pub async fn clear(&self) -> laravel::Result<()> {
        laravel::cache::store(&self.store)?
            .put(
                &self.generation_key(),
                Uuid::new_v4().to_string(),
                GENERATION_TTL,
            )
            .await
    }

    fn excludes(&self, request: &Request) -> bool {
        self.lifetime.is_zero()
            || request.method() != Method::GET
            || request.extension::<Session>().is_some()
            || self
                .excluded_paths
                .iter()
                .any(|path| request.resembles(path))
            || [
                "cookie",
                "authorization",
                "range",
                "if-range",
                "if-match",
                "if-none-match",
                "if-modified-since",
                "if-unmodified-since",
                "x-requested-with",
                "x-livewire",
                "x-livewire-navigate",
                "x-inertia",
            ]
            .iter()
            .any(|name| request.headers().contains_key(*name))
            || has_directive(request.headers(), &["no-cache", "no-store", "max-age"])
            || request.headers().contains_key(header::PRAGMA)
            || url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .any(|(key, _)| {
                    self.excluded_query_parameters.iter().any(|name| {
                        key == name.as_str()
                            || key
                                .strip_prefix(name.as_str())
                                .is_some_and(|rest| rest.starts_with('['))
                    })
                })
    }

    fn key(&self, request: &Request, generation: &str) -> String {
        let mut hash = Sha256::new();
        hash_field(&mut hash, request.full_url().as_bytes());
        hash_field(&mut hash, request.method().as_str().as_bytes());
        // Key all headers, including repeated values, rather than guess how a handler varies.
        let mut names: Vec<_> = request.headers().keys().collect();
        names.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        for name in names {
            hash_field(&mut hash, name.as_str().as_bytes());
            hash.update((request.headers().get_all(name).iter().count() as u64).to_be_bytes());
            for value in request.headers().get_all(name) {
                hash_field(&mut hash, value.as_bytes());
            }
        }
        format!("{}:{generation}:{:x}", self.namespace, hash.finalize())
    }
}

const GENERATION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);

impl Middleware for ResponseCache {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let request = request.into_http();
        let empty_body = request.body().size_hint().exact() == Some(0);
        let request = Request::from_http(request);
        if !empty_body || self.excludes(&request) || request.authenticated().await? {
            return Ok(next.run(request).await);
        }
        let store = laravel::cache::store(&self.store)?;
        let generation = self.generation(&store).await?;
        let key = self.key(&request, &generation);
        if let Some(cached) = store.get::<CachedResponse>(&key).await? {
            return cached.into_response();
        }

        let response = next.run(request).await;
        if !cacheable(&response) {
            return Ok(response);
        }
        // Do not consume an unbounded stream or change its delivery/error semantics.
        let Some(length) = response.body().size_hint().exact() else {
            return Ok(response);
        };
        if length > self.max_body_bytes as u64 {
            return Ok(response);
        }
        let (parts, body) = response.into_http().into_parts();
        let collected = http_body_util::Limited::new(body, self.max_body_bytes)
            .collect()
            .await
            .map_err(std::io::Error::other)?;
        if collected.trailers().is_some() {
            return Ok(Response::from_http(http::Response::from_parts(
                parts,
                Body::new(collected),
            )));
        }
        let bytes = collected.to_bytes();
        let cached = CachedResponse {
            status: parts.status.as_u16(),
            headers: parts
                .headers
                .iter()
                .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
                .collect(),
            body: bytes.to_vec(),
        };
        store.put(&key, cached, self.lifetime).await?;
        Ok(Response::from_http(http::Response::from_parts(
            parts,
            Body::from(bytes),
        )))
    }
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn has_directive(headers: &http::HeaderMap, excluded: &[&str]) -> bool {
    headers.get_all(header::CACHE_CONTROL).iter().any(|value| {
        value.to_str().map_or(true, |value| {
            value.split(',').any(|part| {
                let name = part.split('=').next().unwrap_or_default().trim();
                excluded
                    .iter()
                    .any(|excluded| name.eq_ignore_ascii_case(excluded))
            })
        })
    })
}

fn cacheable(response: &Response) -> bool {
    let headers = response.headers();
    let media_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim();
    response.status().is_success()
        && response.status() != StatusCode::PARTIAL_CONTENT
        && !matches!(response.version(), Version::HTTP_09 | Version::HTTP_10)
        && response.extensions().is_empty()
        && ![
            "set-cookie",
            "content-range",
            "connection",
            "transfer-encoding",
            "trailer",
            "upgrade",
            "keep-alive",
            "proxy-authenticate",
            "proxy-authorization",
            "te",
            "content-disposition",
            "x-csrf-token",
            "x-xsrf-token",
            "age",
            "expires",
        ]
        .iter()
        .any(|name| headers.contains_key(*name))
        && !has_directive(
            headers,
            &["private", "no-cache", "no-store", "max-age", "s-maxage"],
        )
        && !headers.get_all(header::VARY).iter().any(|value| {
            value.to_str().map_or(true, |value| {
                value.split(',').any(|name| name.trim() == "*")
            })
        })
        && (media_type.eq_ignore_ascii_case("text/html")
            || media_type.eq_ignore_ascii_case("text/plain")
            || media_type.eq_ignore_ascii_case("application/atom+xml")
            || media_type.eq_ignore_ascii_case("application/rss+xml")
            || media_type.eq_ignore_ascii_case("application/xml")
            || media_type.eq_ignore_ascii_case("text/xml")
            || media_type.eq_ignore_ascii_case("application/json"))
}

#[derive(Serialize, Deserialize)]
struct CachedResponse {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
    body: Vec<u8>,
}

impl CachedResponse {
    fn into_response(self) -> laravel::Result<Response> {
        let mut response = Response::from_http(http::Response::new(Body::from(self.body)));
        *response.status_mut() = StatusCode::from_u16(self.status)?;
        for (name, value) in self.headers {
            response.headers_mut().append(
                HeaderName::from_bytes(name.as_bytes())?,
                HeaderValue::from_bytes(&value)?,
            );
        }
        Ok(response)
    }
}

#[cfg(doctest)]
mod guide {
    include!(concat!(env!("OUT_DIR"), "/documentation.rs"));
}
