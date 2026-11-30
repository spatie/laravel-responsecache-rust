use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use axum::body::{Body, HttpBody};
use http::{HeaderName, HeaderValue, StatusCode, Version, header};
use http_body_util::BodyExt;
use laravel::http::Response;
use serde::{Deserialize, Serialize};

use crate::ResponseCache;

#[derive(Clone, Default)]
pub(crate) struct Admissions(Arc<Mutex<HashMap<String, bool>>>);

pub(crate) fn has_directive(headers: &http::HeaderMap, excluded: &[&str]) -> bool {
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

pub(crate) fn cacheable(response: &Response) -> bool {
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
        && ([
            "text/html",
            "text/plain",
            "application/atom+xml",
            "application/rss+xml",
            "application/xml",
            "text/xml",
            "application/json",
        ]
        .iter()
        .any(|kind| media_type.eq_ignore_ascii_case(kind))
            || media_type.ends_with("+json"))
}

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
    ) -> laravel::Result<(Response, Option<CachedResponse>)> {
        if !cacheable(&response) || !self.profile.should_cache_response(&response) {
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
            replacer.prepare(&mut cached.body)?;
        }
        cached.body_changed(&bytes);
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

    pub(crate) fn restore(&self, mut cached: CachedResponse) -> laravel::Result<Response> {
        let original = cached.body.clone();
        for replacer in &self.replacers {
            replacer.replace(&mut cached.body)?;
        }
        cached.body_changed(&original);
        cached.into_response()
    }
}

impl CachedResponse {
    pub(crate) fn body_changed(&mut self, original: &[u8]) {
        if self.body != original {
            self.headers
                .retain(|(name, _)| name != "etag" && name != "content-length");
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
