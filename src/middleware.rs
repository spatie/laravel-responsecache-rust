use axum::body::HttpBody;
use http::{Method, header};
use laravel::{
    http::{Middleware, Next, Request, Response},
    session::Session,
};

use crate::{
    ResponseCache,
    events::*,
    response::{Admissions, CachedResponse, has_directive},
};

/// Explicitly bypass cache reads and writes. Install before the cache middleware.
#[derive(Clone, Debug)]
pub struct DoNotCacheResponse;

/// Use the provider's lazy cache service, including application container overrides.
#[derive(Clone, Debug)]
pub struct CacheResponse;

impl Middleware for CacheResponse {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        laravel::resolve::<ResponseCache>()
            .await?
            .handle(request, next)
            .await
    }
}

impl Middleware for DoNotCacheResponse {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        request.extensions_mut().insert(self.clone());
        Ok(next.run(request).await)
    }
}

impl ResponseCache {
    fn excludes(&self, request: &Request) -> bool {
        !self.config.enabled
            || self.config.lifetime.is_zero()
            || request.method() != Method::GET
            || request.extension::<Session>().is_some()
            || request.extension::<DoNotCacheResponse>().is_some()
            || !self.profile.enabled(request)
            || !self.profile.should_cache_request(request)
            || self
                .config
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
            || self
                .config
                .excluded_request_headers
                .iter()
                .any(|name| request.headers().contains_key(name))
            || self
                .config
                .bypass
                .as_ref()
                .is_some_and(|(name, value)| request.headers().get(name) == Some(value))
            || has_directive(request.headers(), &["no-cache", "no-store", "max-age"])
            || request.headers().contains_key(header::PRAGMA)
            || url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .any(|(key, _)| {
                    self.config.excluded_query_parameters.iter().any(|name| {
                        key == name.as_str()
                            || key
                                .strip_prefix(name.as_str())
                                .is_some_and(|rest| rest.starts_with('['))
                    })
                })
    }

    pub(crate) fn debug_headers(
        &self,
        response: &mut Response,
        key: &str,
        created: i64,
        hit: bool,
    ) -> laravel::Result<()> {
        if let Some(headers) = &self.config.debug {
            response.headers_mut().insert(
                headers.status.clone(),
                if hit { "HIT" } else { "MISS" }.parse()?,
            );
            response
                .headers_mut()
                .insert(headers.time.clone(), created.to_string().parse()?);
            if hit {
                response.headers_mut().insert(
                    headers.age.clone(),
                    (laravel::now().timestamp().as_second() - created)
                        .max(0)
                        .to_string()
                        .parse()?,
                );
            }
            if laravel::config().app.debug {
                response
                    .headers_mut()
                    .insert(headers.key.clone(), key.parse()?);
            }
        }
        Ok(())
    }
}

impl Middleware for ResponseCache {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let request = request.into_http();
        let empty_body = request.body().size_hint().exact() == Some(0);
        let mut request = Request::from_http(request);
        if !empty_body || self.excludes(&request) || request.authenticated().await? {
            return Ok(next.run(request).await);
        }
        let lifetime = self.profile.lifetime(&request, self.config.lifetime);
        if lifetime.is_zero() {
            return Ok(next.run(request).await);
        }
        let store = laravel::cache::store(&self.config.store)?;
        let key = self.key(&request, &store).await?;
        let url = request.full_url();
        let admissions = request
            .extension::<Admissions>()
            .cloned()
            .unwrap_or_default();
        request.extensions_mut().insert(admissions.clone());
        if let Some(grace) = self.config.grace {
            return self
                .handle_flexible(request, next, &key, (lifetime, grace), admissions)
                .await;
        }
        if let Some(bytes) = store.get::<Vec<u8>>(&key).await? {
            let cached: CachedResponse = self.serializer.deserialize(&bytes)?;
            let created = cached.created;
            let mut response = self.restore(cached)?;
            self.debug_headers(&mut response, &key, created, true)?;
            laravel::event::dispatch(ResponseCacheHit {
                url,
                age_seconds: (laravel::now().timestamp().as_second() - created).max(0),
                tags: self.config.tags.clone(),
            })
            .await?;
            return Ok(response);
        }
        laravel::event::dispatch(CacheMissed { url }).await?;
        let response = next.run(request).await;
        let (mut response, cached) = self.capture(response).await?;
        let Some(cached) = cached else {
            return Ok(response);
        };
        let created = cached.created;
        if self.admitted(&key, &admissions).await? {
            store
                .put(&key, self.serializer.serialize(&cached)?, lifetime)
                .await?;
        }
        self.debug_headers(&mut response, &key, created, false)?;
        Ok(response)
    }
}
