use std::{
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};

use laravel::http::{Next, Request, Response};

use crate::{
    ResponseCache,
    events::{CacheMissed, ResponseCacheHit},
    response::{Admissions, CachedResponse},
};

#[derive(Debug)]
struct SkipCache;
impl fmt::Display for SkipCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("response is not eligible for flexible caching")
    }
}
impl std::error::Error for SkipCache {}

impl ResponseCache {
    pub(crate) async fn handle_flexible(
        &self,
        request: Request,
        next: Next,
        key: &str,
        durations: (Duration, Duration),
        admissions: Admissions,
    ) -> laravel::Result<Response> {
        let store = laravel::cache::store(&self.config.store)?;
        let url = request.full_url();
        let original = Arc::new(Mutex::new(None));
        let fresh = original.clone();
        let cache = self.clone();
        let owned_key = key.to_owned();
        let result = store
            .flexible(
                key,
                durations.0,
                durations.0.saturating_add(durations.1),
                move || async move {
                    let response = next.run(request).await;
                    let (response, cached) = cache.capture(response).await?;
                    let id = cached.as_ref().map(|cached| cached.id.clone());
                    *fresh
                        .lock()
                        .map_err(|error| std::io::Error::other(error.to_string()))? =
                        Some((id, response));
                    let Some(cached) = cached else {
                        return Err(SkipCache.into());
                    };
                    if !cache.admitted(&owned_key, &admissions).await? {
                        return Err(SkipCache.into());
                    }
                    cache.serializer.serialize(&cached)
                },
            )
            .await;

        let bytes: Vec<u8> = match result {
            Ok(bytes) => bytes,
            Err(error) if error.downcast_ref::<SkipCache>().is_some() => {
                let response = original
                    .lock()
                    .map_err(|error| std::io::Error::other(error.to_string()))?
                    .take()
                    .map(|(_, response)| response);
                laravel::event::dispatch(CacheMissed { url }).await?;
                return response.ok_or(error);
            }
            Err(error) => return Err(error),
        };
        let cached: CachedResponse = self.serializer.deserialize(&bytes)?;
        let created = cached.created;
        // A background refresh can finish before flexible returns its stale value.
        // Match the representation ID, not whether the callback happened to run.
        let fresh = {
            let mut original = original
                .lock()
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            if original
                .as_ref()
                .is_some_and(|(id, _)| id.as_ref() == Some(&cached.id))
            {
                original.take().map(|(_, response)| response)
            } else {
                None
            }
        };
        let hit = fresh.is_none();
        let mut response = match fresh {
            Some(response) => response,
            None => self.restore(cached)?,
        };
        self.debug_headers(&mut response, key, created, hit)?;
        if hit {
            laravel::event::dispatch(ResponseCacheHit {
                url,
                age_seconds: (laravel::now().timestamp().as_second() - created).max(0),
                tags: self.config.tags.clone(),
            })
            .await?;
        } else {
            laravel::event::dispatch(CacheMissed { url }).await?;
        }
        Ok(response)
    }
}
