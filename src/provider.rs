use laravel::foundation::ServiceProvider;
use spatie_package_tools::Package;

use crate::{Config, ResponseCache};

/// Register typed defaults, a lazy overridable cache service, and `responsecache:clear`.
/// Middleware placement remains explicit; this provider never installs global middleware.
pub fn service_provider() -> impl ServiceProvider {
    Package::<Config>::new("responsecache")
        .config(|config, env| {
            config.set(Config::from_env(env));
        })
        .command::<Clear>()
        .register(|app| {
            app.singleton(|app| async move {
                Ok(ResponseCache::from_config(
                    app.config().section::<Config>().clone(),
                ))
            });
        })
}

/// Clear all responses, a URL, or selected tags in the configured namespace.
#[derive(Debug, clap::Parser)]
#[command(name = "responsecache:clear")]
struct Clear {
    /// Invalidate every representation of this relative or absolute URL.
    #[arg(long, conflicts_with = "tag")]
    url: Option<String>,
    /// Invalidate any of these route/global tags. May be repeated.
    #[arg(long)]
    tag: Vec<String>,
}

#[laravel::console::command]
impl Clear {
    async fn handle(
        self,
        cache: laravel::container::Inject<ResponseCache>,
        console: &mut laravel::console::Console,
    ) -> laravel::Result<()> {
        if let Some(url) = self.url {
            cache.forget(&url).await?;
        } else if !self.tag.is_empty() {
            cache.clear_tags(&self.tag).await?;
        } else {
            cache.clear().await?;
        }
        console.info("Response cache cleared!");
        Ok(())
    }
}
