//! Storage HTTP routes carrying `#[utoipa::path]` annotations.
//!
//! Both handlers are live and go through the configured `object_store`
//! backend, so the same code serves local disk and any remote store.
//! `get_file` used to be a stub hosting only the `#[utoipa::path]`
//! annotation, with an `actix_files::Files` mount doing the real work --
//! that mount could only ever read local disk, so it is gone.
//! `BinaryBlob` is the phantom request-body schema both routes
//! reference.
//!
//! The file-level `#![expect(clippy::exhaustive_structs)]` (active
//! under `openapi-spec`) is scoped here because utoipa's derives emit
//! `pub struct`s without `#[non_exhaustive]` -- and the lint locations
//! aren't reachable through a function- or item-level `#[expect]`.

#![cfg_attr(
    feature = "openapi-spec",
    expect(
        clippy::exhaustive_structs,
        reason = "utoipa emits sibling pub structs without #[non_exhaustive]; only file scope can silence the lint",
    ),
)]

use std::net::IpAddr;
use std::path::Path;

use actix_web::http::header;
use actix_web::{HttpRequest, HttpResponse, HttpResponseBuilder, web};
use edge_toolkit::ws::AgentConnectionState;
use edge_toolkit::ws_server::{AgentRegistry, IpBlocklist, is_valid_agent_id};
use et_hub_backplane::{Backplane, Presence};
use et_path::Filename;
use futures_util::StreamExt as _;
use object_store::{ObjectStore, ObjectStoreExt as _, PutPayload};
use tracing::{info, warn};

use crate::StorageError;

/// Object key for `filename` inside `agent_id`'s bucket.
///
/// Every backend addresses objects the same way, so this is the one place the `<agent_id>/<filename>` layout is
/// spelled out -- it is also what keeps a local-disk store laid out exactly as the previous fs implementation.
///
/// The key is built from the two names as its two parts, never parsed from them joined, so a separator in either is
/// encoded rather than read as another level, and `object_store` encodes a `.` or `..` part as well. An agent id that
/// passes [`validate_names`] and a [`Filename`] give a key one level inside the agent's bucket.
#[must_use]
pub fn object_path(agent_id: &str, filename: &Filename) -> object_store::path::Path {
    object_store::path::Path::from_iter([agent_id, filename.as_ref()])
}

/// Check that a request path's `agent_id` and `filename` name a file inside that agent's bucket, giving the filename.
///
/// # Errors
///
/// [`StorageError::InvalidAgentId`] when `agent_id` is not one an agent may hold, and
/// [`StorageError::InvalidFilename`] when `filename` is not a [`Filename`], such as a nested or absolute path.
pub fn validate_names(agent_id: &str, filename: &str) -> Result<Filename, StorageError> {
    if !is_valid_agent_id(agent_id) {
        return Err(StorageError::InvalidAgentId);
    }
    Ok(Filename::try_new(filename)?)
}

/// Extract and validate the `{agent_id}`/`{filename}` pair from the request path, refusing a blocked client.
///
/// Every storage route starts here, so a client the hub has blocked loses its storage at the same moment it loses its
/// WebSocket. A request with no socket peer has no address to block.
fn agent_and_filename(req: &HttpRequest, blocklist: &IpBlocklist) -> Result<(String, Filename), StorageError> {
    if let Some(peer) = req.peer_addr()
        && blocklist.is_blocked(peer.ip())
    {
        warn!("Refused a storage request from blocked IP {}", peer.ip());
        return Err(StorageError::Blocked);
    }
    // Decoded once, in full: `match_info` keeps a `%`, `/` or `+` percent-encoded, so `model%2Bcpu.json` would reach
    // validation with a `%` in it and be refused. A decoded separator is still refused there.
    let (agent_id, filename): (String, String) = req.match_info().load()?;
    let filename = validate_names(&agent_id, &filename)?;
    Ok((agent_id, filename))
}

/// Attach the object's `ETag` header to a response when the backend reported one.
///
/// `object_store` surfaces an entity tag on writes (`PutResult`) and reads (`ObjectMeta`) for every backend that
/// has one -- the S3 MD5/opaque tag, or a size+mtime tag for local disk -- and `None` only when a backend cannot
/// produce one. Emitting it lets S3 clients (and HTTP conditional requests) observe the same tag the store holds.
fn insert_etag(response: &mut HttpResponseBuilder, e_tag: Option<&str>) {
    if let Some(etag) = e_tag {
        let _inserted = response.insert_header((header::ETAG, etag));
    }
}

/// Phantom type used to label binary request/response bodies as `string`/`binary`.
///
/// Never constructed at runtime; only exists under the `openapi-spec` feature
/// so the `utoipa::ToSchema` derive has something to attach to.
#[cfg(feature = "openapi-spec")]
#[derive(utoipa::ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct BinaryBlob(#[expect(dead_code)] Vec<u8>);

/// Upload a file to an agent's storage bucket.
///
/// Only the agent that owns the bucket may write to it: the agent must be connected, and the request must come from
/// the address it is connected from. The path component must be a single filename, not a nested path.
#[cfg_attr(
    feature = "openapi-spec",
    utoipa::path(
        put,
        path = "/storage/{agent_id}/{filename}",
        tag = "storage",
        params(
            ("agent_id" = String, Path, description = "Agent identifier (must be a connected agent)"),
            ("filename" = Filename, Path, description = "Filename to write")
        ),
        request_body(
            content = inline(BinaryBlob),
            content_type = "application/octet-stream",
            description = "Raw file bytes"
        ),
        responses(
            (status = 200, description = "File stored", headers(
                ("ETag" = String, description = "Entity tag of the stored object")
            )),
            (status = 400, description = "Invalid agent id or filename"),
            (status = 403, description = "Address blocked, agent not connected, or request not from its address"),
            (status = 404, description = "Agent not found")
        ),
    ),
)]
#[expect(
    clippy::future_not_send,
    reason = "actix-web Payload is !Send by design; handler runs on actix's single-threaded runtime",
)]
pub async fn put_file<S>(
    req: HttpRequest,
    mut payload: web::Payload,
    registry: web::Data<AgentRegistry<S>>,
    store: web::Data<dyn ObjectStore>,
) -> Result<HttpResponse, StorageError>
where
    S: Clone + Send + 'static,
{
    let (agent_id, filename) = agent_and_filename(&req, &registry.blocklist)?;

    // The socket peer, as the hub takes an agent's address from when it connects, so the two compare like for like.
    let peer_ip = req.peer_addr().ok_or(StorageError::NoPeerAddress)?.ip();
    let backplane = req.app_data::<web::Data<Backplane>>().cloned().unwrap_or_default();
    require_bucket_owner(&backplane, &registry, &agent_id, peer_ip).await?;

    // The body is buffered rather than streamed to the store.
    // `ObjectStore::put` takes a whole payload, and the alternative (`put_multipart`) buys streaming at the
    // cost of chunk bookkeeping that these payloads -- module output and captured frames -- do not need. The
    // buffer also gives the tty preview below the bytes for free, where the previous fs implementation could
    // rely on re-reading the file it had just written.
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = payload.next().await {
        body.extend_from_slice(&chunk?);
    }
    // Asked again now the body is in, since the agent may have disconnected, moved or been blocked while it streamed.
    require_bucket_owner(&backplane, &registry, &agent_id, peer_ip).await?;

    let path = object_path(&agent_id, &filename);
    info!("Agent {} storing file: {}", agent_id, path);
    let put_result = store.put(&path, PutPayload::from(body.clone())).await?;
    if is_image_filename(Path::new(filename.as_ref())) {
        note_stored_image(&agent_id, &path, &body);
    }

    let mut response = HttpResponse::Ok();
    insert_etag(&mut response, put_result.e_tag.as_deref());
    Ok(response.finish())
}

/// Fail unless `peer_ip` is unblocked and is the address `agent_id` is connected from.
///
/// That address is the one its bucket accepts writes from. The blocklist is asked here too, since an eviction can
/// land while an upload's body is still streaming in.
async fn require_bucket_owner<S>(
    backplane: &Backplane,
    registry: &AgentRegistry<S>,
    agent_id: &str,
    peer_ip: IpAddr,
) -> Result<(), StorageError>
where
    S: Send,
{
    if registry.blocklist.is_blocked(peer_ip) {
        return Err(StorageError::Blocked);
    }
    let owner_ip = connected_owner_ip(backplane, registry, agent_id).await?;
    if peer_ip.to_canonical() == owner_ip.to_canonical() {
        Ok(())
    } else {
        Err(StorageError::RequesterNotBucketOwner)
    }
}

/// The address `agent_id` is connected from.
///
/// A socket open on this hub is current by definition, so a local record holding a live session answers first.
/// Otherwise the shared directory decides, since the agent may be connected through another hub, or may have moved to
/// one since its record here was written. A local record that says connected with no session behind it -- one
/// restored from a saved registry -- is not proof of a connection, and a hub with no backplane treats it as offline.
#[expect(
    clippy::single_call_fn,
    reason = "the ownership lookup of require_bucket_owner, kept apart from the address comparison",
)]
async fn connected_owner_ip<S>(
    backplane: &Backplane,
    registry: &AgentRegistry<S>,
    agent_id: &str,
) -> Result<IpAddr, StorageError>
where
    S: Send,
{
    let local = registry
        .agents
        .lock()?
        .get(agent_id)
        .map(|record| (record.state.clone(), record.last_known_ip, record.session.is_some()));
    if let Some((AgentConnectionState::Connected, ip, true)) = local {
        return Ok(ip);
    }
    match backplane.presence(agent_id).await? {
        Presence::Connected { last_known_ip, .. } => Ok(last_known_ip),
        Presence::Disconnected => Err(StorageError::AgentNotConnected),
        Presence::Unknown if local.is_some() => Err(StorageError::AgentNotConnected),
        Presence::Unknown => Err(StorageError::AgentNotFound),
    }
}

/// Log a stored image, and show it on the terminal when the `tty-image` feature is on.
///
/// `put_file` is the only path a file reaches storage through, so it is where every stored file can be watched
/// exactly once with an accurate byte count and zero extra I/O -- a separate filesystem watcher would duplicate
/// that work, risk observing a write mid-flight, and could not see a remote backend at all.
#[expect(
    clippy::single_call_fn,
    reason = "the stored-image step of put_file, which carries the feature gate",
)]
fn note_stored_image(agent_id: &str, path: &object_store::path::Path, body: &[u8]) {
    info!("Agent {} stored image {} ({} bytes)", agent_id, path, body.len());
    #[cfg(feature = "tty-image")]
    show_image_on_tty(body);
}

/// Render a thumbnail of the just-stored image bytes directly to stdout.
///
/// This lets the operator actually *see* what was stored, rather than just its filename and byte count. It
/// bypasses `tracing` entirely and writes straight to the terminal: the escape sequences (ANSI
/// truecolor half-block art -- see the `tty_image` module) are tty-only presentation, not structured log
/// data, and would otherwise get shipped to the OTLP log exporter as log-record noise. Decode/render
/// failures (a corrupt upload, a non-terminal stdout) only cost tty visibility, not the request, so they're
/// reported via `warn!` rather than via `?`.
///
/// Takes bytes rather than a path because the object may never exist on the local filesystem -- with a remote
/// backend there is nothing to re-read.
#[cfg(feature = "tty-image")]
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of put_file; kept separate for readability and testing",
)]
fn show_image_on_tty(bytes: &[u8]) {
    if let Err(error) = crate::tty_image::render_bytes(bytes) {
        warn!("failed to render stored image to tty: {error}");
    }
}

/// Return whether `filename`'s extension marks it as an image, for the tty log line in [`put_file`].
///
/// Extension-only: the handler streams bytes straight to disk without buffering, so sniffing magic bytes
/// would need a peek-buffer or a post-write read-back, while the filename is already on hand for free.
#[must_use]
pub fn is_image_filename(filename: &Path) -> bool {
    const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
    filename
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| IMAGE_EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(ext)))
}

/// Download a file previously written to the named agent's storage bucket.
#[cfg_attr(
    feature = "openapi-spec",
    utoipa::path(
        get,
        path = "/storage/{agent_id}/{filename}",
        tag = "storage",
        params(
            ("agent_id" = String, Path, description = "Agent identifier"),
            ("filename" = Filename, Path, description = "Stored filename")
        ),
        responses(
            (status = 200, description = "Stored file contents", content_type = "application/octet-stream", headers(
                ("ETag" = String, description = "Entity tag of the stored object")
            )),
            (status = 400, description = "Invalid agent id or filename"),
            (status = 403, description = "Client address blocked"),
            (status = 404, description = "No such file")
        ),
    ),
)]
#[expect(
    clippy::future_not_send,
    reason = "actix-web HttpRequest is !Send by design; handler runs on actix's single-threaded runtime",
)]
pub async fn get_file<S>(
    req: HttpRequest,
    registry: web::Data<AgentRegistry<S>>,
    store: web::Data<dyn ObjectStore>,
) -> Result<HttpResponse, StorageError> {
    let (agent_id, filename) = agent_and_filename(&req, &registry.blocklist)?;
    let path = object_path(&agent_id, &filename);

    // A missing object is a 404, not a 500, and it is the one store error worth distinguishing. Matched rather
    // than mapped because `.map_err` is banned outside this workspace's designated error-wrapper modules.
    let object = match store.get(&path).await {
        Ok(object) => object,
        Err(object_store::Error::NotFound { .. }) => return Err(StorageError::ObjectNotFound),
        Err(error) => return Err(error.into()),
    };
    // Read the entity tag off the metadata before `bytes()` consumes the `GetResult`.
    let e_tag = object.meta.e_tag.clone();
    let body = object.bytes().await?;

    let mut response = HttpResponse::Ok();
    let _typed = response.content_type("application/octet-stream");
    insert_etag(&mut response, e_tag.as_deref());
    Ok(response.body(body))
}

/// Return a stored object's metadata without its body (S3 `HeadObject`).
///
/// Same addressing and 404 handling as [`get_file`], but the response carries headers only: the object's `ETag`
/// and its size as `Content-Length`. S3 clients issue `HEAD` to stat an object (existence, size, entity tag)
/// before downloading, so it reports the same `ETag` a `GET` would.
#[cfg_attr(
    feature = "openapi-spec",
    utoipa::path(
        head,
        path = "/storage/{agent_id}/{filename}",
        tag = "storage",
        params(
            ("agent_id" = String, Path, description = "Agent identifier"),
            ("filename" = Filename, Path, description = "Stored filename")
        ),
        responses(
            (status = 200, description = "Object metadata (no body)", headers(
                ("ETag" = String, description = "Entity tag of the stored object"),
                ("Content-Length" = i64, description = "Size of the stored object in bytes")
            )),
            (status = 400, description = "Invalid agent id or filename"),
            (status = 403, description = "Client address blocked"),
            (status = 404, description = "No such file")
        ),
    ),
)]
#[expect(
    clippy::future_not_send,
    reason = "actix-web HttpRequest is !Send by design; handler runs on actix's single-threaded runtime",
)]
pub async fn head_file<S>(
    req: HttpRequest,
    registry: web::Data<AgentRegistry<S>>,
    store: web::Data<dyn ObjectStore>,
) -> Result<HttpResponse, StorageError> {
    let (agent_id, filename) = agent_and_filename(&req, &registry.blocklist)?;
    let path = object_path(&agent_id, &filename);

    let meta = match store.head(&path).await {
        Ok(meta) => meta,
        Err(object_store::Error::NotFound { .. }) => return Err(StorageError::ObjectNotFound),
        Err(error) => return Err(error.into()),
    };

    // `no_chunking` sets Content-Length to the object's size so a `HEAD` reports it exactly as the matching
    // `GET` would, without sending a body.
    let mut response = HttpResponse::Ok();
    let _typed = response.content_type("application/octet-stream");
    let _sized = response.no_chunking(meta.size);
    insert_etag(&mut response, meta.e_tag.as_deref());
    Ok(response.finish())
}
