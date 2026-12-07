use std::{borrow::Cow, sync::Arc, time::Duration};

use laravel::{cache::Repository, http::Request};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Config, events::*, extensions::*};

/// Profile-driven response middleware and invalidation for one application namespace.
#[derive(Clone, Debug)]
#[must_use]
pub struct ResponseCache {
    pub(crate) config: Config,
    pub(crate) namespace: String,
    pub(crate) profile: Arc<dyn CacheProfile>,
    pub(crate) hasher: Arc<dyn RequestHasher>,
    pub(crate) replacers: Vec<Arc<dyn Replacer>>,
    pub(crate) serializer: Arc<dyn Serializer>,
    pub(crate) route_lifetime: Option<Duration>,
}

const GENERATION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);

impl ResponseCache {
    /// Select a native cache store and a namespace. Defaults to seven days and 2 MiB.
    pub fn new(store: impl Into<String>, namespace: &str) -> Self {
        Self::from_config(Config {
            store: store.into(),
            namespace: namespace.into(),
            ..Config::default()
        })
    }

    /// Construct explicitly from the application's final typed configuration section.
    pub fn from_config(config: Config) -> Self {
        Self {
            namespace: format!(
                "responsecache:v4:{}",
                hex::encode(Sha256::digest(config.namespace.as_bytes()))
            ),
            config,
            profile: Arc::new(CacheAllSuccessfulGetRequests),
            hasher: Arc::new(DefaultHasher),
            replacers: vec![Arc::new(crate::replacers::CsrfTokenReplacer)],
            serializer: Arc::new(JsonSerializer),
            route_lifetime: None,
        }
    }

    /// Set the TTL. Zero bypasses reads and writes.
    pub fn lifetime(mut self, lifetime: Duration) -> Self {
        self.route_lifetime = Some(lifetime);
        self
    }
    /// Serve stale responses during this grace period while the framework refreshes them.
    /// Background refresh is process-local work, not a durable queued job.
    pub fn flexible(mut self, grace: Duration) -> Self {
        self.config.grace = Some(grace);
        self
    }
    /// Set the maximum cacheable body size. Streams bypass caching.
    pub fn max_body_bytes(mut self, bytes: usize) -> Self {
        self.config.max_body_bytes = bytes;
        self
    }
    /// Exclude a native path pattern, such as `password/*`.
    pub fn exclude_path(mut self, pattern: impl Into<String>) -> Self {
        self.config.excluded_paths.push(pattern.into());
        self
    }
    /// Bypass a decoded query key, including its bracketed forms.
    pub fn exclude_query_parameter(mut self, name: impl Into<String>) -> Self {
        self.config.excluded_query_parameters.push(name.into());
        self
    }
    /// Opt in to ignoring a tracking parameter. Other raw query fields remain unchanged.
    pub fn ignore_query_parameter(mut self, name: impl Into<String>) -> Self {
        self.config.ignored_query_parameters.push(name.into());
        self
    }
    /// Assign route tags, in addition to any configured global tags.
    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.config.tags.extend(tags.into_iter().map(Into::into));
        self.config.tags.sort();
        self.config.tags.dedup();
        self
    }
    /// Use an application-owned policy.
    pub fn profile(mut self, profile: impl CacheProfile) -> Self {
        self.profile = Arc::new(profile);
        self
    }
    /// Use an application-owned request hasher.
    pub fn hasher(mut self, hasher: impl RequestHasher) -> Self {
        self.hasher = Arc::new(hasher);
        self
    }
    /// Append an ordered response replacer.
    pub fn replacer(mut self, replacer: impl Replacer) -> Self {
        self.replacers.push(Arc::new(replacer));
        self
    }
    /// Replace the entire replacer chain, including the default CSRF token replacer.
    pub fn replacers(mut self, replacers: Vec<Arc<dyn Replacer>>) -> Self {
        self.replacers = replacers;
        self
    }
    /// Use an application-owned response serializer.
    pub fn serializer(mut self, serializer: impl Serializer) -> Self {
        self.serializer = Arc::new(serializer);
        self
    }

    pub(crate) fn normalized_url(&self, url: &str) -> String {
        if self.config.ignored_query_parameters.is_empty() {
            return url.into();
        }
        let Some((base, query)) = url.split_once('?') else {
            return url.into();
        };
        let query = query
            .split('&')
            .filter(|part| {
                let key = url::form_urlencoded::parse(part.as_bytes())
                    .next()
                    .map(|(key, _)| key.into_owned())
                    .unwrap_or_default();
                !self.config.ignored_query_parameters.iter().any(|name| {
                    key == *name
                        || key
                            .strip_prefix(name)
                            .is_some_and(|rest| rest.starts_with('['))
                })
            })
            .collect::<Vec<_>>()
            .join("&");
        if query.is_empty() {
            base.into()
        } else {
            format!("{base}?{query}")
        }
    }

    fn generation_key(&self, scope: &str) -> String {
        format!(
            "responsecache:{}",
            hex::encode(Sha256::digest(
                format!("{}:generation:{scope}", self.namespace).as_bytes()
            ))
        )
    }

    async fn generation(&self, store: &Repository, scope: &str) -> laravel::Result<String> {
        let key = self.generation_key(scope);
        for _ in 0..3 {
            if let Some(generation) = store.get(&key).await? {
                return Ok(generation);
            }
            store
                .add(&key, Uuid::new_v4().to_string(), GENERATION_TTL)
                .await?;
        }
        Err(laravel::Error::msg(
            "response cache generation could not be initialized",
        ))
    }

    pub(crate) async fn key(
        &self,
        request: &Request,
        store: &Repository,
    ) -> laravel::Result<String> {
        let url = self.normalized_url(&request.full_url());
        let hash = self.hash_url(request, &url).await?;
        let mut generations = vec![
            self.generation(store, "all").await?,
            self.generation(store, &format!("url:{url}")).await?,
            self.generation(store, &format!("request:{hash}")).await?,
        ];
        let mut tags: Vec<_> = self.config.tags.iter().collect();
        tags.sort();
        tags.dedup();
        for tag in tags {
            generations.push(self.generation(store, &format!("tag:{tag}")).await?);
        }
        Ok(format!(
            "responsecache:{}",
            hex::encode(Sha256::digest(
                format!("{}:{}:{hash}", self.namespace, generations.join(":")).as_bytes()
            ))
        ))
    }

    /// Hash a native request using this handle's hasher, normalized URL and suffix.
    /// Requires an application context when the profile resolves authentication.
    ///
    /// # Errors
    /// Returns the profile's suffix-resolution error, unless `CacheNameSuffix` overrides it.
    pub async fn hash_for(&self, request: &Request) -> laravel::Result<String> {
        self.hash_url(request, &self.normalized_url(&request.full_url()))
            .await
    }

    async fn hash_url(&self, request: &Request, url: &str) -> laravel::Result<String> {
        let suffix = match request.extension::<CacheNameSuffix>() {
            Some(suffix) => Cow::Borrowed(suffix.0.as_str()),
            None => Cow::Owned(self.profile.suffix(request).await?),
        };
        Ok(self.hasher.hash(request, url, &suffix))
    }

    async fn invalidate(&self, scopes: Vec<String>) -> laravel::Result<()> {
        laravel::event::dispatch(ClearingResponseCache).await?;
        let result = async {
            let store = laravel::cache::store(&self.config.store)?;
            for scope in scopes {
                store
                    .put(
                        &self.generation_key(&scope),
                        Uuid::new_v4().to_string(),
                        GENERATION_TTL,
                    )
                    .await?;
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            laravel::event::dispatch(ClearingResponseCacheFailed).await?;
        } else {
            laravel::event::dispatch(ClearedResponseCache).await?;
        }
        result
    }

    /// Invalidate this entire namespace without flushing unrelated values or locks.
    /// In-flight writers retain their old generation. Requires an application context.
    ///
    /// # Errors
    /// Returns native store-resolution, cache-backend or event-listener errors.
    pub async fn clear(&self) -> laravel::Result<()> {
        self.invalidate(vec!["all".into()]).await
    }
    /// Invalidate every method, user suffix and tag partition of a URL.
    /// Relative URLs resolve against the native application's configured URL.
    ///
    /// # Errors
    /// Returns URL parsing errors and the same invalidation errors as [`Self::clear`].
    pub async fn forget(&self, url: &str) -> laravel::Result<()> {
        self.forget_urls(&[url]).await
    }
    /// Invalidate multiple relative or absolute URLs in one operation.
    /// Accepts borrowed slices of strings or string slices without converting collections.
    ///
    /// # Errors
    /// Returns URL parsing errors before invalidation starts, or errors from [`Self::clear`].
    pub async fn forget_urls(&self, urls: &[impl AsRef<str>]) -> laravel::Result<()> {
        let base = url::Url::parse(&laravel::config().app.url)?;
        let scopes = urls
            .iter()
            .map(|url| {
                Ok(format!(
                    "url:{}",
                    self.normalized_url(base.join(url.as_ref())?.as_str())
                ))
            })
            .collect::<laravel::Result<Vec<_>>>()?;
        self.invalidate(scopes).await
    }
    /// Invalidate just this request's method, custom hasher inputs and suffix across tags.
    /// A synthetic request may carry `CacheNameSuffix` to select another user's partition.
    ///
    /// # Errors
    /// Returns errors from [`Self::hash_for`] or [`Self::clear`].
    pub async fn forget_request(&self, request: &Request) -> laravel::Result<()> {
        self.invalidate(vec![format!("request:{}", self.hash_for(request).await?)])
            .await
    }
    /// Invalidate responses containing any of the supplied tags. Empty tags do nothing.
    /// Uses namespace generations because the native framework has no tagged repositories.
    ///
    /// # Errors
    /// Returns the same invalidation errors as [`Self::clear`].
    pub async fn clear_tags(&self, tags: &[impl AsRef<str>]) -> laravel::Result<()> {
        self.invalidate(
            tags.iter()
                .map(|tag| format!("tag:{}", tag.as_ref()))
                .collect(),
        )
        .await
    }
}
