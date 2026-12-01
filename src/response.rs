use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use axum::body::{Body, HttpBody};
use http::{HeaderName, HeaderValue, StatusCode, header};
use http_body_util::BodyExt;
use laravel::{http::Response, session::Session};
use serde::{Deserialize, Serialize};

use crate::ResponseCache;

#[derive(Clone, Default)]
pub(crate) struct Admissions(Arc<Mutex<HashMap<String, bool>>>);

/// Bounded HTTP representation passed to custom serializers.
#[derive(Debug, Serialize, Deserialize)]
pub struct CachedResponse {
    /// Unique representation identity. Preserve this during encoding and decoding.
    pub id: String,
    /// HTTP status code.
    pub status: u16,
    /// All header values, including repeated and non-UTF-8 values.
    pub headers: Vec<(String, Vec<u8>)>,
    /// Binary-safe body, after prepare hooks.
    pub body: Vec<u8>,
    /// Storage time as Unix seconds from the framework clock.
    pub created: i64,
}

impl ResponseCache {
    pub(crate) async fn capture(
        &self,
        response: Response,
        session: Option<&Session>,
    ) -> laravel::Result<(Response, Option<CachedResponse>)> {
        if !self.profile.should_cache_response(&response) {
            return Ok((response, None));
        }
        let Some(length) = response.body().size_hint().exact() else {
            return Ok((response, None));
        };
        if length > self.config.max_body_bytes as u64 {
            return Ok((response, None));
        }
        let (parts, body) = response.into_http().into_parts();
        let collected = http_body_util::Limited::new(body, self.config.max_body_bytes)
            .collect()
            .await
            .map_err(std::io::Error::other)?;
        if collected.trailers().is_some() {
            return Ok((
                Response::from_http(http::Response::from_parts(parts, Body::new(collected))),
                None,
            ));
        }
        let bytes = collected.to_bytes();
        let mut cached = CachedResponse {
            id: uuid::Uuid::new_v4().to_string(),
            status: parts.status.as_u16(),
            headers: parts
                .headers
                .iter()
                .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
                .collect(),
            body: bytes.to_vec(),
            created: laravel::now().timestamp().as_second(),
        };
        for replacer in &self.replacers {
            replacer.prepare(&mut cached, session)?;
        }
        cached.body_changed(&bytes);
        cached.remove_cookies();
        Ok((
            Response::from_http(http::Response::from_parts(parts, Body::from(bytes))),
            Some(cached),
        ))
    }

    pub(crate) async fn admitted(
        &self,
        key: &str,
        admissions: &Admissions,
    ) -> laravel::Result<bool> {
        let minimum = &self.config.minimum_requests;
        if minimum.count <= 1 {
            return Ok(true);
        }
        if let Some(admitted) = admissions
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied()
        {
            return Ok(admitted);
        }
        let counters =
            laravel::cache::store(minimum.store.as_deref().unwrap_or(&self.config.store))?;
        let admitted = counters
            .increment_or_add(&format!("{key}:requests"), 1, minimum.lifetime)
            .await?
            >= minimum.count;
        admissions
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.into(), admitted);
        Ok(admitted)
    }

    pub(crate) fn restore(
        &self,
        mut cached: CachedResponse,
        session: Option<&Session>,
    ) -> laravel::Result<Response> {
        let original = cached.body.clone();
        for replacer in &self.replacers {
            replacer.replace(&mut cached, session)?;
        }
        cached.body_changed(&original);
        cached.remove_cookies();
        cached.into_response()
    }
}

impl CachedResponse {
    fn remove_cookies(&mut self) {
        self.headers
            .retain(|(name, _)| !name.eq_ignore_ascii_case(header::SET_COOKIE.as_str()));
    }

    pub(crate) fn body_changed(&mut self, original: &[u8]) {
        if self.body != original {
            self.headers.retain(|(name, _)| {
                !name.eq_ignore_ascii_case("etag") && !name.eq_ignore_ascii_case("content-length")
            });
        }
    }
    pub(crate) fn into_response(self) -> laravel::Result<Response> {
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
