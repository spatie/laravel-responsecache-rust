use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use laravel::{
    http::{Middleware, Next, Request, Response},
    session::Session,
};

use crate::{ResponseCache, events::*, response::Admissions};

/// Explicitly bypass cache reads and writes. Install before the cache middleware.
#[derive(Clone, Debug)]
pub struct DoNotCacheResponse;

/// Use the provider's lazy cache service, including application container overrides.
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct CacheResponse {
    lifetime: Option<Duration>,
    tags: Vec<String>,
    grace: Option<Duration>,
}

impl CacheResponse {
    /// Use the provider's profile and configuration without route overrides.
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the profile's lifetime for this route. Zero bypasses caching.
    pub fn lifetime(mut self, lifetime: Duration) -> Self {
        self.lifetime = Some(lifetime);
        self
    }

    /// Add route invalidation tags to the provider's tags.
    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.tags.extend(tags.into_iter().map(Into::into));
        self
    }

    /// Serve stale during a native background refresh for this grace period.
    pub fn flexible(mut self, grace: Duration) -> Self {
        self.grace = Some(grace);
        self
    }
}

#[derive(Clone, Default)]
pub(crate) struct CacheVeto(Arc<AtomicBool>);

impl CacheVeto {
    pub(crate) fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl Middleware for CacheResponse {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let mut cache = (*laravel::resolve::<ResponseCache>().await?).clone();
        if let Some(lifetime) = self.lifetime {
            cache = cache.lifetime(lifetime);
        }
        if let Some(grace) = self.grace {
            cache = cache.flexible(grace);
        }
        cache.tags(self.tags.clone()).handle(request, next).await
    }
}

impl Middleware for DoNotCacheResponse {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        if let Some(veto) = request.extension::<CacheVeto>() {
            veto.0.store(true, Ordering::SeqCst);
        }
        request.extensions_mut().insert(self.clone());
        Ok(next.run(request).await)
    }
}

impl ResponseCache {
    fn excludes(&self, request: &Request) -> bool {
        !self.config.enabled
            || request.extension::<DoNotCacheResponse>().is_some()
            || !self.profile.enabled(request)
            || !self.profile.should_cache_request(request)
            || self
                .config
                .excluded_paths
                .iter()
                .any(|path| request.resembles(path))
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
        let mut request = request;
        if self.excludes(&request) {
            return Ok(next.run(request).await);
        }
        let lifetime = self
            .route_lifetime
            .unwrap_or_else(|| self.profile.lifetime(&request, self.config.lifetime));
        if lifetime.is_zero() {
            return Ok(next.run(request).await);
        }
        let store = laravel::cache::store(&self.config.store)?;
        let key = self.key(&request, &store).await?;
        let session = request.extension::<Session>().cloned();
        let url = request.full_url();
        let veto = request
            .extension::<CacheVeto>()
            .cloned()
            .unwrap_or_default();
        request.extensions_mut().insert(veto.clone());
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
        let cached = async {
            store
                .get::<Vec<u8>>(&key)
                .await?
                .map(|bytes| self.serializer.deserialize(&bytes))
                .transpose()
        }
        .await
        .unwrap_or_else(|error| {
            laravel::report(error);
            None
        });
        if let Some(cached) = cached {
            let created = cached.created;
            let mut response = self.restore(cached, session.as_ref())?;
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
        if veto.is_set() {
            return Ok(response);
        }
        let (mut response, cached) = self.capture(response, session.as_ref()).await?;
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
