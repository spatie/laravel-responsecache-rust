//! Application-owned policy and representation extension points.

use std::{fmt::Debug, time::Duration};

use futures_util::future::BoxFuture;
use laravel::http::{Request, Response};
use laravel::session::Session;
use sha2::{Digest, Sha256};

pub use crate::response::CachedResponse;

/// Native request extension overriding the profile's suffix for this request.
#[derive(Clone, Debug)]
pub struct CacheNameSuffix(pub String);

/// Decide which requests and responses to cache, their lifetime, and their partition.
/// Custom profiles own their policy, including non-GET methods and private responses.
pub trait CacheProfile: Debug + Send + Sync + 'static {
    /// Whether caching is enabled for this request.
    fn enabled(&self, _request: &Request) -> bool {
        true
    }
    /// Request eligibility checks.
    fn should_cache_request(&self, _request: &Request) -> bool {
        true
    }
    /// Response eligibility checks.
    fn should_cache_response(&self, _response: &Response) -> bool {
        true
    }
    /// Override the configured duration for this request.
    fn lifetime(&self, _request: &Request, configured: Duration) -> Duration {
        configured
    }
    /// Partition by the native authenticated user identity, or an empty guest suffix.
    /// Override to share entries or add application-specific partitions.
    fn suffix<'a>(&'a self, request: &'a Request) -> BoxFuture<'a, laravel::Result<String>> {
        Box::pin(async move {
            laravel::resolve::<dyn laravel_http::http::identity::Identify>()
                .await?
                .user_key(request)
                .await
                .map(Option::unwrap_or_default)
        })
    }
}

/// Cache non-AJAX GETs whose response is successful or a redirect and text or JSON.
#[derive(Debug)]
pub struct CacheAllSuccessfulGetRequests;
impl CacheProfile for CacheAllSuccessfulGetRequests {
    fn should_cache_request(&self, request: &Request) -> bool {
        request.method() == http::Method::GET && !request.ajax()
    }

    fn should_cache_response(&self, response: &Response) -> bool {
        let content_type = response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        (response.status().is_success() || response.status().is_redirection())
            && (content_type.starts_with("text/")
                || content_type.contains("/json")
                || content_type.contains("+json"))
    }
}

/// Customize request identity. Implementations must include all output-varying inputs.
pub trait RequestHasher: Debug + Send + Sync + 'static {
    /// Hash a request with the normalized URL and profile suffix.
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String;
}

/// Length-framed SHA-256 over the normalized URL, method, and profile suffix.
/// Cookies and headers do not partition entries. Override for header-dependent content.
#[derive(Debug)]
pub struct DefaultHasher;

impl RequestHasher for DefaultHasher {
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String {
        let mut hash = Sha256::new();
        hash_field(&mut hash, url.as_bytes());
        hash_field(&mut hash, request.method().as_str().as_bytes());
        hash_field(&mut hash, suffix.as_bytes());
        format!("{:x}", hash.finalize())
    }
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

/// Transform a stored copy and restore dynamic content on hits.
///
/// Hooks receive the whole serializable representation and the current native session.
/// Changed bodies lose ETag and Content-Length automatically; cookies are never stored.
pub trait Replacer: Debug + Send + Sync + 'static {
    /// Replace dynamic content with a placeholder before storage.
    fn prepare(
        &self,
        response: &mut CachedResponse,
        session: Option<&Session>,
    ) -> laravel::Result<()>;
    /// Restore dynamic content before serving a cache hit.
    fn replace(
        &self,
        response: &mut CachedResponse,
        session: Option<&Session>,
    ) -> laravel::Result<()>;
}

/// Customize the wire encoding stored through the framework repository.
pub trait Serializer: Debug + Send + Sync + 'static {
    /// Encode a response snapshot, preserving all its fields.
    fn serialize(&self, response: &CachedResponse) -> laravel::Result<Vec<u8>>;
    /// Decode an encoded response.
    fn deserialize(&self, bytes: &[u8]) -> laravel::Result<CachedResponse>;
}

/// Binary-safe JSON response encoding.
#[derive(Debug)]
pub struct JsonSerializer;
impl Serializer for JsonSerializer {
    fn serialize(&self, response: &CachedResponse) -> laravel::Result<Vec<u8>> {
        Ok(serde_json::to_vec(response)?)
    }
    fn deserialize(&self, bytes: &[u8]) -> laravel::Result<CachedResponse> {
        Ok(serde_json::from_slice(bytes)?)
    }
}
