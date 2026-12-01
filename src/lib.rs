#![doc = include_str!("../README.md")]

mod cache;
mod config;
mod flexible;
mod middleware;
mod response;

pub mod events;
pub mod extensions;
pub mod replacers;

pub use cache::ResponseCache;
pub use config::{Config, DebugHeaders, MinimumRequests, service_provider};
pub use middleware::{CacheResponse, DoNotCacheResponse};

#[cfg(doctest)]
mod guide {
    include!(concat!(env!("OUT_DIR"), "/documentation.rs"));
}
