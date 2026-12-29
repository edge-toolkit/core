#![cfg_attr(doc, doc = include_str!("../README.md"))]
#![cfg_attr(feature = "docs", doc = "## Feature flags")]
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(all(feature = "board", not(feature = "std")))]
extern crate alloc;

#[cfg(feature = "std")]
use std::path::PathBuf;
#[cfg(feature = "std")]
use std::sync::{Arc, PoisonError};

#[cfg(feature = "std")]
use actix_web::web;
#[cfg(feature = "std")]
use actix_web_thiserror::ResponseError;
#[cfg(feature = "std")]
use object_store::ObjectStore;
#[cfg(feature = "std")]
use object_store::local::LocalFileSystem;
#[cfg(feature = "std")]
use serde::Deserialize;
#[cfg(feature = "std")]
use serde_default::DefaultFromSerde;
#[cfg(feature = "std")]
use thiserror::Error;

#[cfg(feature = "board")]
pub mod picoserve;
#[cfg(feature = "std")]
pub mod routes;
#[cfg(feature = "tty-image")]
pub mod tty_image;

#[cfg(feature = "std")]
pub use self::routes::{get_file, head_file, put_file};

/// Default storage directory.
#[cfg(feature = "std")]
#[must_use]
pub fn default_storage_folder() -> PathBuf {
    let project_root = edge_toolkit::config::get_project_root();
    project_root.join("services/ws-server/storage")
}

/// `file://` URL for [`default_storage_folder`], the backend used when nothing is configured.
///
/// This is the default baked into [`StorageConfig::url`], so the local-disk backend is expressed the same way
/// as any other -- as a URL -- rather than being inferred later from an absent field.
#[cfg(feature = "std")]
#[must_use]
pub fn default_storage_url() -> String {
    file_url(&default_storage_folder())
}

/// Render `path` as a `file://` URL.
///
/// `Url::from_directory_path` only fails for a non-absolute path, and every caller here passes an absolute one
/// (the project root, or a tempdir). The fallback keeps this infallible rather than forcing a `Result` through
/// serde's default hook, and is not reachable for an absolute input on any platform.
#[cfg(feature = "std")]
#[must_use]
pub fn file_url(path: &std::path::Path) -> String {
    url::Url::from_directory_path(path).map_or_else(|()| format!("file://{}", path.display()), String::from)
}

/// Storage config.
#[cfg(feature = "std")]
#[derive(Clone, Debug, DefaultFromSerde, Deserialize)]
#[cfg_attr(feature = "env-schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct StorageConfig {
    /// `object_store` backend URL, defaulting to local disk under [`default_storage_folder`].
    ///
    /// One field rather than a path plus an optional override: the backend has exactly one source of truth, and
    /// the default is declared here rather than reconstructed inside [`build_store`]. Anything `object_store`
    /// recognises for a compiled-in backend works -- a `file:` URL naming an absolute directory, `s3://bucket`
    /// (including S3-compatible servers), `memory://`. Credentials, endpoint and addressing style come from each
    /// backend's own standard environment variables rather than config keys of our own, so an operator configures
    /// a store exactly as they would for any other client of it.
    #[serde(default = "default_storage_url")]
    #[cfg_attr(feature = "env-schema", schemars(extend("default" = null)))]
    pub url: String,
}

#[cfg(feature = "std")]
impl StorageConfig {
    /// Build a config for an explicit backend URL.
    #[must_use]
    pub const fn new(url: String) -> Self {
        Self { url }
    }

    /// Build a config for a local directory, for callers holding a path rather than a URL.
    #[must_use]
    pub fn local(path: &std::path::Path) -> Self {
        Self { url: file_url(path) }
    }
}

/// Shared handle to the configured backend, held in actix app data and by the routes.
#[cfg(feature = "std")]
pub type SharedStore = Arc<dyn ObjectStore>;

#[cfg(feature = "std")]
#[derive(Debug, Error, ResponseError)]
#[non_exhaustive]
pub enum StorageError {
    #[error("invalid filename")]
    #[response(status = 400, reason = "BAD_REQUEST")]
    InvalidFilename(#[from] et_path::FilenameError),

    #[error("invalid agent id")]
    #[response(status = 400, reason = "BAD_REQUEST")]
    InvalidAgentId,

    /// The request path's `{agent_id}` and `{filename}` could not be read, which a storage route never routes.
    #[error("invalid storage path")]
    #[response(status = 400, reason = "BAD_REQUEST")]
    InvalidPath(#[from] serde::de::value::Error),

    #[error("client address blocked")]
    #[response(status = 403, reason = "FORBIDDEN")]
    Blocked,

    #[error("agent not found")]
    #[response(status = 404, reason = "NOT_FOUND")]
    AgentNotFound,

    #[error("agent is not connected")]
    #[response(status = 403, reason = "FORBIDDEN")]
    AgentNotConnected,

    #[error("requester is not the agent that owns this bucket")]
    #[response(status = 403, reason = "FORBIDDEN")]
    RequesterNotBucketOwner,

    /// Every listener is TCP, so a request without a peer means the server was bound wrongly.
    #[error("request has no peer address")]
    NoPeerAddress,

    #[error("no such object")]
    #[response(status = 404, reason = "NOT_FOUND")]
    ObjectNotFound,

    #[error("agent registry lock poisoned")]
    AgentRegistryPoisoned,

    #[error("hub backplane unavailable")]
    #[response(status = 503, reason = "SERVICE_UNAVAILABLE")]
    Backplane(#[from] et_hub_backplane::BackplaneError),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Payload(#[from] actix_web::error::PayloadError),

    #[error(transparent)]
    Store(#[from] object_store::Error),

    #[error(transparent)]
    StoreUrl(#[from] url::ParseError),
}

// `PoisonError<T>` is generic over the guard type; a generic `From` impl
// lets `?` drop the `T` and surface the variant directly.
#[cfg(feature = "std")]
impl<T> From<PoisonError<T>> for StorageError {
    fn from(_source: PoisonError<T>) -> Self {
        Self::AgentRegistryPoisoned
    }
}

/// Build the backend described by `config`.
///
/// Remote backends are configured from the process environment, so credentials can be supplied as separate
/// environment variables (a mounted Kubernetes secret, say) instead of being embedded in the URL. `object_store`
/// errors clearly if the URL names a backend whose feature is not compiled in -- currently only `aws`, plus the
/// always-present `file` and `memory`.
#[cfg(feature = "std")]
pub fn build_store(config: &StorageConfig) -> Result<SharedStore, StorageError> {
    let parsed = url::Url::parse(&config.url)?;

    // `file` is the one scheme handled here rather than by object_store's own dispatch.
    // `parse_url_opts` maps it to `LocalFileSystem::new()` -- no prefix -- which would resolve every
    // `<agent_id>/<filename>` key against the filesystem root instead of the configured directory. Prefixing the
    // store is what makes keys relative, matching how every remote backend already behaves, and the directory
    // has to exist first for `new_with_prefix` to accept it (which also preserves first-run behaviour).
    if parsed.scheme() == "file" {
        let root = parsed.to_file_path().unwrap_or_else(|()| PathBuf::from(parsed.path()));
        fs_err::create_dir_all(&root)?;
        return Ok(Arc::new(LocalFileSystem::new_with_prefix(&root)?));
    }

    // Every other scheme gets the process environment as options, which is object_store's documented pattern
    // (see `parse_url_opts`) and the reason each backend can be configured -- credentials included -- from
    // separate environment variables rather than from secrets embedded in the URL. `builder_opts!` lowercases
    // each key and silently skips ones the backend does not recognise, so the whole environment can be handed
    // over: `AWS_SECRET_ACCESS_KEY`, `GOOGLE_SERVICE_ACCOUNT_KEY`, `AZURE_STORAGE_ACCOUNT_KEY` and friends each
    // land on their own backend, which is what makes a Kubernetes secret mounted as an env var work here.
    // Doing this per-scheme with each builder's own `from_env` would have given S3 that treatment and quietly
    // denied it to the others.
    let (store, _prefix) = object_store::parse_url_opts(&parsed, std::env::vars())?;
    Ok(Arc::from(store))
}

/// Register `PUT`, `GET` and `HEAD` on `/storage/{agent_id}/{filename}`.
///
/// # Panics
///
/// Panics if `config` describes a backend that cannot be constructed (an unparsable URL, a scheme whose
/// backend is not compiled in, or an unusable local path). That is a misconfigured deployment rather than a
/// runtime condition, so it fails at startup instead of turning every later request into a 500.
#[cfg(feature = "std")]
#[expect(
    clippy::panic,
    reason = "an unbuildable backend is a misconfigured deployment; fail at startup, not on every request",
)]
pub fn configure<S>(cfg: &mut web::ServiceConfig, config: &StorageConfig)
where
    S: Clone + Send + 'static,
{
    let store = match build_store(config) {
        Ok(store) => store,
        Err(error) => panic!("storage backend is misconfigured: {error}"),
    };
    let _configured = cfg
        .app_data(web::Data::<dyn ObjectStore>::from(store))
        .route("/storage/{agent_id}/{filename}", web::put().to(put_file::<S>))
        .route("/storage/{agent_id}/{filename}", web::get().to(get_file::<S>))
        .route("/storage/{agent_id}/{filename}", web::head().to(head_file::<S>));
}
