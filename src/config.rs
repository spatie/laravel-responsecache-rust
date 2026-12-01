use std::{fmt, time::Duration};

use http::{HeaderName, HeaderValue};
use laravel::config::Env;

/// Native typed response-cache section. Install the provider to load environment defaults.
#[derive(Clone)]
pub struct Config {
    /// Enable reads and writes.
    pub enabled: bool,
    /// A configured native store name.
    pub store: String,
    /// Independent application namespace.
    pub namespace: String,
    /// Default response lifetime.
    pub lifetime: Duration,
    /// Optional stale-while-revalidate grace period, using the native flexible cache.
    pub grace: Option<Duration>,
    /// Largest bounded response to store.
    pub max_body_bytes: usize,
    /// Framework path patterns excluded from caching.
    pub excluded_paths: Vec<String>,
    /// Decoded query keys that bypass caching.
    pub excluded_query_parameters: Vec<String>,
    /// Query keys omitted from identity. Defaults to common tracking parameters.
    pub ignored_query_parameters: Vec<String>,
    /// Additional request headers that bypass caching.
    pub excluded_request_headers: Vec<HeaderName>,
    /// Exact header/value pair that bypasses reads and writes. Redacted in Debug.
    pub bypass: Option<(HeaderName, HeaderValue)>,
    /// Global invalidation tags.
    pub tags: Vec<String>,
    /// Minimum eligible misses before storage.
    pub minimum_requests: MinimumRequests,
    /// Optional diagnostic headers.
    pub debug: Option<DebugHeaders>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            store: "memory".into(),
            namespace: "public-pages".into(),
            lifetime: Duration::from_secs(604_800),
            grace: None,
            max_body_bytes: 2 * 1024 * 1024,
            excluded_paths: Vec::new(),
            excluded_query_parameters: Vec::new(),
            ignored_query_parameters: [
                "utm_source",
                "utm_medium",
                "utm_campaign",
                "utm_term",
                "utm_content",
                "gclid",
                "fbclid",
            ]
            .map(String::from)
            .to_vec(),
            excluded_request_headers: ["x-livewire", "x-livewire-navigate", "x-inertia"]
                .map(HeaderName::from_static)
                .to_vec(),
            bypass: None,
            tags: Vec::new(),
            minimum_requests: MinimumRequests::default(),
            debug: None,
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("enabled", &self.enabled)
            .field("store", &self.store)
            .field("namespace", &self.namespace)
            .field("lifetime", &self.lifetime)
            .field("tags", &self.tags)
            .field("minimum_requests", &self.minimum_requests)
            .field("debug", &self.debug)
            .finish_non_exhaustive()
    }
}

/// Request-admission counters held by the framework store.
#[derive(Clone, Debug)]
pub struct MinimumRequests {
    /// Cache the response at this count. Zero and one both store the first response.
    pub count: i64,
    /// Fixed counting window, starting at the first eligible miss.
    pub lifetime: Duration,
    /// Optional separate native counter store.
    pub store: Option<String>,
}
impl Default for MinimumRequests {
    fn default() -> Self {
        Self {
            count: 1,
            lifetime: Duration::from_secs(86_400),
            store: None,
        }
    }
}

/// Configurable diagnostics, disabled by default.
#[derive(Clone, Debug)]
pub struct DebugHeaders {
    /// HIT or MISS.
    pub status: HeaderName,
    /// Age in seconds, on hits only.
    pub age: HeaderName,
    /// Time of storage as Unix seconds.
    pub time: HeaderName,
    /// Cache key, emitted only when the application enables debug mode.
    pub key: HeaderName,
}
impl Default for DebugHeaders {
    fn default() -> Self {
        Self {
            status: HeaderName::from_static("x-cache-status"),
            age: HeaderName::from_static("x-cache-age"),
            time: HeaderName::from_static("x-cache-time"),
            key: HeaderName::from_static("x-cache-key"),
        }
    }
}

impl Config {
    pub(crate) fn from_env(env: &Env) -> Self {
        let mut config = Self::default();
        config.enabled = env.get("RESPONSE_CACHE_ENABLED").unwrap_or(config.enabled);
        config.store = env.get("RESPONSE_CACHE_DRIVER").unwrap_or(config.store);
        config.namespace = env
            .get("RESPONSE_CACHE_NAMESPACE")
            .unwrap_or(config.namespace);
        config.lifetime = Duration::from_secs(
            env.get("RESPONSE_CACHE_LIFETIME")
                .unwrap_or(config.lifetime.as_secs()),
        );
        config.minimum_requests.count = env
            .get("RESPONSE_CACHE_MINIMUM_REQUESTS")
            .unwrap_or(config.minimum_requests.count);
        config.minimum_requests.lifetime = Duration::from_secs(
            env.get("RESPONSE_CACHE_MINIMUM_REQUESTS_LIFETIME")
                .unwrap_or(config.minimum_requests.lifetime.as_secs()),
        );
        config.minimum_requests.store = env.get("RESPONSE_CACHE_MINIMUM_REQUESTS_STORE");
        if let (Some(name), Some(value)) = (
            env.get::<HeaderName>("CACHE_BYPASS_HEADER_NAME"),
            env.get::<HeaderValue>("CACHE_BYPASS_HEADER_VALUE"),
        ) {
            config.bypass = Some((name, value));
        }
        if let Some(tag) = env
            .get::<String>("RESPONSE_CACHE_TAG")
            .filter(|tag| !tag.is_empty())
        {
            config.tags.push(tag);
        }
        if env.get("APP_DEBUG").unwrap_or(false) {
            config.debug = Some(DebugHeaders::default());
        }
        config
    }
}
