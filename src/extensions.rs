//! Application-owned policy and representation extension points.

use std::{fmt::Debug, time::Duration};

use laravel::http::{Request, Response};
use sha2::{Digest, Sha256};

pub use crate::response::CachedResponse;

/// Select which otherwise safe public responses to cache.
///
/// Safety exclusions (sessions, cookies, authentication, streams) cannot be relaxed.
pub trait CacheProfile: Debug + Send + Sync + 'static {
    /// Whether caching is enabled for this request.
    fn enabled(&self, _request: &Request) -> bool {
        true
    }
    /// Additional request eligibility checks.
    fn should_cache_request(&self, _request: &Request) -> bool {
        true
    }
    /// Additional response eligibility checks.
    fn should_cache_response(&self, _response: &Response) -> bool {
        true
    }
    /// Override the configured duration for this request.
    fn lifetime(&self, _request: &Request, configured: Duration) -> Duration {
        configured
    }
    /// Partition public representations, for example by application locale.
    fn suffix(&self, _request: &Request) -> String {
        String::new()
    }
}

/// Cache all eligible successful public GET responses.
#[derive(Debug)]
pub struct CacheAllSuccessfulGetRequests;
impl CacheProfile for CacheAllSuccessfulGetRequests {}

/// Customize request identity. Implementations must include all output-varying inputs.
pub trait RequestHasher: Debug + Send + Sync + 'static {
    /// Hash a request with the normalized URL and profile suffix.
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String;
}

/// Length-framed SHA-256 over the URL, method, suffix and every header value.
#[derive(Debug)]
pub struct DefaultHasher;

impl RequestHasher for DefaultHasher {
    fn hash(&self, request: &Request, url: &str, suffix: &str) -> String {
        let mut hash = Sha256::new();
        hash_field(&mut hash, url.as_bytes());
        hash_field(&mut hash, request.method().as_str().as_bytes());
        hash_field(&mut hash, suffix.as_bytes());
        let mut names: Vec<_> = request.headers().keys().collect();
        names.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        for name in names {
            hash_field(&mut hash, name.as_str().as_bytes());
            hash.update((request.headers().get_all(name).iter().count() as u64).to_be_bytes());
            for value in request.headers().get_all(name) {
                hash_field(&mut hash, value.as_bytes());
            }
        }
        format!("{:x}", hash.finalize())
    }
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

/// Transform a stored copy and restore dynamic content on hits.
///
/// Only bounded public bodies reach this hook. Session/CSRF forms remain uncached.
/// Changed bodies lose ETag and Content-Length automatically.
pub trait Replacer: Debug + Send + Sync + 'static {
    /// Replace dynamic content with a placeholder before storage.
    fn prepare(&self, body: &mut Vec<u8>) -> laravel::Result<()>;
    /// Restore dynamic content before serving a cache hit.
    fn replace(&self, body: &mut Vec<u8>) -> laravel::Result<()>;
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
