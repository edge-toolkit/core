//! Covers the server's routes, served in process: the form, the registry, static files, and each answer `/register`
//! gives -- and the names a generated certificate covers.
#![cfg(test)]

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use actix_web::dev::{Service, ServiceResponse};
use actix_web::http::StatusCode;
use actix_web::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use actix_web::test as served;
use actix_web::{App, web};
use et_gpu_probe_server::registry::RegistryTree;
use et_gpu_probe_server::{advertised_names, app, nip_io};
use pretty_assertions::assert_eq;
use serde_json::Value;

/// The registry's header.
const HEADER: &str = "probe_set: 1\n";

/// The registry's one file of entries, holding one known signature.
const ENTRIES: &str = r#"signatures:
  - interface: webgpu-split
    label: "An iPhone"
    seen:
      - browser: safari
        os: ios
        cpu_arch: aarch64
        gpu: apple
        backend: metal
        window: private
    results:
      fma: "33800001"
      mad: "7"
"#;

/// A submission of a new signature, as a page posts it.
const NEW: &str = r#"{"interface": "webgpu-clear", "label": "New", "results": {"a": "1"},
  "seen": {"browser": "firefox", "os": "linux", "cpu_arch": "x86_64", "gpu": "intel", "backend": "vulkan",
  "window": "normal"}}"#;

/// The server's routes, adding to a registry directory at `path` and serving the files under `root`.
#[expect(
    clippy::future_not_send,
    reason = "actix serves in process on the test's own thread, and its service is not Send"
)]
async fn service(
    path: PathBuf,
    root: Option<PathBuf>,
) -> impl Service<actix_http::Request, Response = ServiceResponse, Error = actix_web::Error> {
    let registry = web::Data::new(RegistryTree::new(path));
    served::init_service(App::new().configure(|config| app::configure(config, registry, root))).await
}

/// A directory holding a registry directory, `registry`, and a probe page, removed when the guard drops.
///
/// The registry is [`HEADER`] and [`ENTRIES`], filed as the `webgpu-split` interface's.
fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs_err::create_dir_all(dir.path().join("registry/curated")).unwrap();
    fs_err::write(dir.path().join("registry/header.yaml"), HEADER).unwrap();
    fs_err::write(dir.path().join("registry/curated/webgpu-split.yaml"), ENTRIES).unwrap();
    fs_err::write(dir.path().join("index.html"), "<p>probe page</p>").unwrap();
    dir
}

/// What `/register` answers `body`, sent as JSON, with: the status, and the JSON reply's `ok` and `message`.
#[expect(
    clippy::future_not_send,
    reason = "actix serves in process on the test's own thread, and its service is not Send"
)]
async fn register(path: PathBuf, body: &str) -> (StatusCode, bool, String) {
    register_as(path, body, "application/json").await
}

/// What `/register` answers `body`, sent as `content_type`, with: the status, and the reply's `ok` and `message`.
#[expect(
    clippy::future_not_send,
    reason = "actix serves in process on the test's own thread, and its service is not Send"
)]
async fn register_as(path: PathBuf, body: &str, content_type: &str) -> (StatusCode, bool, String) {
    let app = service(path, None).await;
    let request = served::TestRequest::post()
        .uri("/register")
        .insert_header(("content-type", content_type))
        .set_payload(body.to_owned())
        .to_request();
    let response = served::call_service(&app, request).await;
    let status = response.status();
    let reply: Value = served::read_body_json(response).await;
    (
        status,
        reply["ok"].as_bool().unwrap(),
        reply["message"].as_str().unwrap().to_owned(),
    )
}

#[actix_rt::test]
async fn the_form_and_what_the_pages_share_are_served_and_never_cached() {
    let dir = workspace();
    let app = service(dir.path().join("registry"), None).await;
    let built_in = [
        ("/submit", "text/html", "import { register } from \"/register.js\""),
        ("/probe.css", "text/css", ".bad {"),
        ("/favicon.svg", "image/svg+xml", "<title>GPU Probe</title>"),
        ("/register.js", "text/javascript", "fetch(\"/register\""),
        ("/propose.js", "text/javascript", "export const proposals"),
    ];
    for (path, kind, holds) in built_in {
        let response = served::call_service(&app, served::TestRequest::get().uri(path).to_request()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers().get(CACHE_CONTROL).unwrap(), "no-store");
        assert!(
            response
                .headers()
                .get(CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(kind)
        );
        let body = served::read_body(response).await;
        assert!(String::from_utf8_lossy(&body).contains(holds), "{path} holds {holds}");
    }
}

#[actix_rt::test]
async fn the_registry_is_served_as_it_stands() {
    let dir = workspace();
    let app = service(dir.path().join("registry"), None).await;
    let response = served::call_service(&app, served::TestRequest::get().uri("/signatures.yaml").to_request()).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(served::read_body(response).await, [HEADER, ENTRIES].concat().as_bytes());

    let missing = service(dir.path().join("missing"), None).await;
    let response = served::call_service(
        &missing,
        served::TestRequest::get().uri("/signatures.yaml").to_request(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[actix_rt::test]
async fn the_registry_is_served_as_json_as_it_stands() {
    let dir = workspace();
    let app = service(dir.path().join("registry"), None).await;
    let request = || served::TestRequest::get().uri("/signatures.json").to_request();
    let response = served::call_service(&app, request()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let document: Value = served::read_body_json(response).await;
    let expected: Value = serde_saphyr::from_str(&[HEADER, ENTRIES].concat()).unwrap();
    assert_eq!(document, expected);

    let missing = service(dir.path().join("missing"), None).await;
    let response = served::call_service(&missing, request()).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    // A file of entries that opens as one but is not YAML reads as text, and fails only as a document.
    let broken = dir.path().join("broken");
    fs_err::create_dir_all(broken.join("curated")).unwrap();
    fs_err::write(broken.join("header.yaml"), HEADER).unwrap();
    fs_err::write(broken.join("curated/webgpu-split.yaml"), "signatures:\n  - [unclosed\n").unwrap();
    let unreadable = service(broken, None).await;
    let response = served::call_service(&unreadable, request()).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[actix_rt::test]
async fn a_probe_page_is_served_from_the_root_given() {
    let dir = workspace();
    let app = service(dir.path().join("registry"), Some(dir.path().to_owned())).await;
    let response = served::call_service(&app, served::TestRequest::get().uri("/").to_request()).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(served::read_body(response).await, b"<p>probe page</p>".as_slice());

    let without = service(dir.path().join("registry"), None).await;
    let response = served::call_service(&without, served::TestRequest::get().uri("/").to_request()).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[actix_rt::test]
async fn a_submission_is_added_then_found_present() {
    let dir = workspace();
    let path = dir.path().join("registry");
    assert_eq!(
        register(path.clone(), NEW).await,
        (StatusCode::OK, true, "added as entry 1 of its interface".to_owned()),
    );
    assert_eq!(
        register(path, NEW).await,
        (StatusCode::OK, true, "already present: New".to_owned()),
    );
}

#[actix_rt::test]
async fn a_body_that_is_not_a_submission_is_a_bad_request() {
    let dir = workspace();
    let (status, accepted, message) = register(dir.path().join("registry"), "not json").await;
    assert_eq!((status, accepted), (StatusCode::BAD_REQUEST, false));
    assert!(message.starts_with("bad submission: "));
}

#[actix_rt::test]
async fn a_submission_not_sent_as_json_is_refused_unread() {
    let dir = workspace();
    let path = dir.path().join("registry");
    // text/plain is what a page on another origin can post with no preflight.
    let (status, accepted, message) = register_as(path.clone(), NEW, "text/plain").await;
    assert_eq!((status, accepted), (StatusCode::UNSUPPORTED_MEDIA_TYPE, false));
    assert!(message.contains("application/json"));
    assert!(!path.join("curated/webgpu-clear.yaml").exists());
}

#[actix_rt::test]
async fn a_submission_past_64_kib_is_refused_unread() {
    let dir = workspace();
    let path = dir.path().join("registry");
    let padded = NEW.replacen('{', &format!("{{{}", " ".repeat(64 * 1024)), 1);
    let (status, accepted, message) = register(path.clone(), &padded).await;
    assert_eq!((status, accepted), (StatusCode::PAYLOAD_TOO_LARGE, false));
    assert!(message.contains("64 KiB"));
    assert!(!path.join("curated/webgpu-clear.yaml").exists());
}

/// What `/status` answers `body`, sent as `content_type`.
#[expect(
    clippy::future_not_send,
    reason = "actix serves in process on the test's own thread, and its service is not Send"
)]
async fn status_as(body: &str, content_type: &str) -> StatusCode {
    let dir = workspace();
    let app = service(dir.path().join("registry"), None).await;
    let request = served::TestRequest::post()
        .uri("/status")
        .insert_header(("content-type", content_type))
        .set_payload(body.to_owned())
        .to_request();
    served::call_service(&app, request).await.status()
}

/// What `/machine` answers a page whose request comes from `peer`, or from no address known.
#[expect(
    clippy::future_not_send,
    reason = "actix serves in process on the test's own thread, and its service is not Send"
)]
async fn machine_from(peer: Option<&str>) -> Value {
    let app = service(workspace().path().join("registry"), None).await;
    let request = served::TestRequest::get().uri("/machine");
    let request = match peer {
        Some(address) => request.peer_addr(address.parse().unwrap()),
        None => request,
    };
    served::call_and_read_body_json(&app, request.to_request()).await
}

#[actix_rt::test]
async fn a_page_on_the_servers_own_machine_is_told_what_machine_that_is() {
    let answer = machine_from(Some("127.0.0.1:50000")).await;
    assert_eq!(answer["local"], Value::Bool(true));
    assert_eq!(answer["os"], std::env::consts::OS);
    assert_eq!(answer["cpu_arch"], std::env::consts::ARCH);
    assert!(answer["cores"].as_u64().is_some_and(|cores| cores > 0));
    assert!(
        answer["fields"]["cpu_version"]
            .as_str()
            .is_some_and(|cpu| !cpu.is_empty())
    );
    assert_eq!(machine_from(Some("[::1]:50000")).await["local"], Value::Bool(true));
}

#[actix_rt::test]
async fn a_page_on_another_machine_is_told_nothing_of_the_servers() {
    for peer in [Some("203.0.113.9:50000"), None] {
        assert_eq!(machine_from(peer).await, serde_json::json!({ "local": false }));
    }
}

#[test]
fn an_address_the_machines_interfaces_hold_is_its_own() {
    use et_gpu_probe_server::machine::is_own_address;
    assert!(is_own_address(IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap());
    assert!(!is_own_address(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9))).unwrap());
    let interfaces = sysinfo::Networks::new_with_refreshed_list().unwrap();
    let held = interfaces
        .values()
        .flat_map(sysinfo::NetworkData::ip_networks)
        .map(|network| network.addr);
    for address in held {
        assert!(is_own_address(address).unwrap());
    }
}

#[actix_rt::test]
async fn a_page_status_is_logged_and_answered_with_no_content() {
    let lines = r#"{"status": ["Submitted.", "Canvas 2D, canvas: already present"]}"#;
    assert_eq!(status_as(lines, "application/json").await, StatusCode::NO_CONTENT);
}

#[actix_rt::test]
async fn a_page_status_that_is_not_lines_is_a_bad_request() {
    assert_eq!(
        status_as(r#"{"status": 1}"#, "application/json").await,
        StatusCode::BAD_REQUEST,
    );
}

#[actix_rt::test]
async fn a_page_status_not_sent_as_json_is_refused_unread() {
    assert_eq!(
        status_as("Submitted.", "text/plain").await,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
    );
}

#[actix_rt::test]
async fn a_page_status_past_64_kib_is_refused_unread() {
    let lines = format!(r#"{{"status": ["{}"]}}"#, "x".repeat(64 * 1024));
    assert_eq!(
        status_as(&lines, "application/json").await,
        StatusCode::PAYLOAD_TOO_LARGE,
    );
}

#[actix_rt::test]
async fn a_submission_the_registry_cannot_hold_is_a_conflict() {
    let dir = workspace();
    let unknown = NEW.replace(r#""window": "normal""#, r#""window": "normal", "colour": "blue""#);
    let (status, accepted, message) = register(dir.path().join("registry"), &unknown).await;
    assert_eq!((status, accepted), (StatusCode::CONFLICT, false));
    assert!(message.contains("colour"));
}

#[actix_rt::test]
async fn a_submission_from_a_browser_the_registry_has_no_name_for_is_recorded() {
    let dir = workspace();
    let unknown = NEW.replace("firefox", "netscape");
    let (status, accepted, _message) = register(dir.path().join("registry"), &unknown).await;
    assert_eq!((status, accepted), (StatusCode::OK, true));
}

#[actix_rt::test]
async fn a_registry_that_cannot_be_read_is_a_server_error() {
    let dir = workspace();
    let (status, accepted, _message) = register(dir.path().join("missing"), NEW).await;
    assert_eq!((status, accepted), (StatusCode::INTERNAL_SERVER_ERROR, false));
}

#[test]
fn plain_http_is_served_only_on_a_loopback_address_unless_insecure_origin_is_given() {
    use clap::Parser as _;
    use et_gpu_probe_server::{Args, StartError};

    let args = |extra: &[&str]| {
        let base = [
            "et-gpu-probe-server",
            "--registry",
            "r.yaml",
            "--cert",
            "c.pem",
            "--key",
            "k.pem",
        ];
        Args::parse_from(base.iter().chain(extra))
    };
    args(&["--http"]).check().unwrap();
    args(&["--http", "--bind", "::1"]).check().unwrap();
    args(&["--bind", "0.0.0.0"]).check().unwrap();
    let refused = args(&["--http", "--bind", "0.0.0.0"]).check().unwrap_err();
    assert!(matches!(refused, StartError::NotLoopback(_)));
    assert!(refused.to_string().contains("0.0.0.0"));
    args(&["--http", "--insecure-origin", "--bind", "0.0.0.0"])
        .check()
        .unwrap();
    // It only loosens --http, so it means nothing without it.
    let lone = Args::try_parse_from([
        "et-gpu-probe-server",
        "--registry",
        "r.yaml",
        "--cert",
        "c.pem",
        "--key",
        "k.pem",
        "--insecure-origin",
    ]);
    assert_eq!(
        lone.unwrap_err().kind(),
        clap::error::ErrorKind::MissingRequiredArgument,
    );
}

#[test]
fn a_certificate_covers_each_public_host_and_each_lan_address_with_its_nip_io_name() {
    let lan = [IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))];
    assert_eq!(nip_io(lan[0]), "10-1-2-3.nip.io");
    assert_eq!(
        advertised_names(&["probe.example".to_owned()], &lan),
        ["probe.example", "10.1.2.3", "10-1-2-3.nip.io"],
    );
    assert_eq!(advertised_names(&[], &[]), Vec::<String>::new());
}
