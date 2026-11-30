//! Native framework events. Listener errors propagate to the caller.

/// An eligible request missed the response cache.
#[derive(Debug, Clone)]
pub struct CacheMissed {
    /// Full requested URL.
    pub url: String,
}

/// A cached response was served.
#[derive(Debug, Clone)]
pub struct ResponseCacheHit {
    /// Full requested URL.
    pub url: String,
    /// Cache age using the framework clock.
    pub age_seconds: i64,
    /// Route tags.
    pub tags: Vec<String>,
}

/// Response invalidation is about to start.
#[derive(Debug, Clone)]
pub struct ClearingResponseCache;
/// Response invalidation succeeded.
#[derive(Debug, Clone)]
pub struct ClearedResponseCache;
/// The cache backend rejected response invalidation.
#[derive(Debug, Clone)]
pub struct ClearingResponseCacheFailed;
