//! Post-process `openapi2zig`'s output into a `wasm32-unknown-unknown`-
//! compatible Zig REST client.
//!
//! `openapi2zig` generates a fully typed client that reaches the network
//! through `std.http.Client.fetch` -- which compiles for
//! `wasm32-freestanding` but can't actually reach the network from a
//! browser sandbox. As of openapi2zig 0.3 the emission has two shapes:
//!
//! * JSON / form / empty bodies route through a single shared
//!   `requestRawWithContentType` (with `requestRaw` a thin default-`content-type`
//!   wrapper over it), which holds the one `client.http.fetch` call.
//! * Binary / text bodies (e.g. `application/octet-stream`) *inline* their
//!   own `client.http.fetch` in the per-operation `*Raw` function rather
//!   than delegating.
//! * Since 0.5, operations that declare headers route through
//!   `requestRawWithContentTypeAndExtraHeaders`, which holds a second copy of
//!   the shared `client.http.fetch`.
//!
//! We funnel everything through one host import. First we swap the body of
//! the shared `requestRawWithContentType` for one that delegates to a single
//! `extern fn js_rest_request(...)` (host-implemented via `fetch()` and
//! `SharedArrayBuffer` in the JS shim), and the extra-headers variant's body
//! for a call to it. Then we rewrite each inlined binary
//! operation to delegate to that same shared function instead of calling
//! `client.http.fetch` directly. Finally we assert no reachable
//! `client.http.fetch` survived and append the extern declaration.
//!
//! Everything else -- schemas, `RawResponse`, `ApiResult`, per-operation
//! wrappers, the unreachable SSE `streamJson` helper -- is left untouched;
//! Zig's lazy evaluation + dead-code elimination shake out the now-unused
//! `std.http.Client`/`std.Io` machinery (verified: the resulting wasm has
//! a single `env.js_rest_request` import and is ~6 KB at `-O ReleaseSmall`).
//!
//! We use `tree-sitter-zig` to find `requestRawWithContentType` by name
//! rather than string-matching its body -- that way `openapi2zig` version
//! bumps that reshuffle the implementation don't break us.

use std::path::Path;
use std::process::Command;

use command_error::CommandExt as _;
use fs_err as fs;
use regex::Regex;
use tree_sitter::{Node, Parser};

use crate::Error;

/// Name of the single shared request function whose body we replace with the host-import dispatch.
///
/// `requestRaw` and every per-operation wrapper funnel through it.
const SHARED_REQUEST_FN: &str = "requestRawWithContentType";

/// The replacement body spliced into [`SHARED_REQUEST_FN`] by [`rewrite`].
const REQUEST_RAW_BODY: &str = include_str!("zig.in/request_raw_body.zig");

/// The shared request function that operations declaring headers call, with a `client.http.fetch` of its own.
///
/// openapi2zig 0.5 emits it beside [`SHARED_REQUEST_FN`] rather than delegating to it, so it is rewritten too.
const EXTRA_HEADERS_REQUEST_FN: &str = "requestRawWithContentTypeAndExtraHeaders";

/// The replacement body spliced into [`EXTRA_HEADERS_REQUEST_FN`] by [`rewrite`], delegating to [`SHARED_REQUEST_FN`].
const REQUEST_RAW_EXTRA_HEADERS_BODY: &str = include_str!("zig.in/request_raw_extra_headers_body.zig");

/// The client struct whose `deinit` is rewritten, so it is found by name rather than as the first `deinit` in the file.
const CLIENT_STRUCT: &str = "Client";

/// The replacement body spliced into the client's `deinit` by [`rewrite`], which no longer touches `std.http.Client`.
///
/// Zig 0.17 no longer compiles `std.http.Client`'s connection pool for `wasm32-freestanding`, and `deinit` is the one
/// call left that reaches it once every request goes through the host import. Calling it fails the build with
/// `lib/std/posix.zig:154:30: error: struct 'posix.system__struct_77' has no member named 'cmsg_align'`.
///
/// Observed building `zig-data1` on the nanoserver lanes at
/// <https://github.com/edge-toolkit/core/commit/ab68c9bb7e22463898b4921826ba92665934bc45>,
/// `https://github.com/edge-toolkit/core/actions/runs/37071616360/job/111052129153`.
const CLIENT_DEINIT_BODY: &str = include_str!("zig.in/client_deinit_body.zig");

/// The `extern fn js_rest_request(...)` declaration appended to the generated client by [`rewrite`].
const JS_REST_REQUEST_EXTERN: &str = include_str!("zig.in/js_rest_request_extern.zig");

/// Regex matching openapi2zig's inlined binary/text-body request tail, for rerouting it to [`SHARED_REQUEST_FN`].
///
/// That `.binary`/`.text` arm (unlike JSON bodies) does not delegate to [`SHARED_REQUEST_FN`]. The regex anchors
/// on the `= requestBody;` payload assignment, which is unique to those ops (JSON ops assign `str.written()`,
/// empty bodies `null`), then skips to the two captures: 1 = content-type, 2 = HTTP method. `[A-Z]+` (not `\w`)
/// keeps it ASCII so no unicode regex feature is needed, and ends on the `RawResponse` struct literal's closing
/// `.body = body,` field -- as of openapi2zig 0.4 that arm hoists the response body into a `const body` and
/// stores it via `.body = body,` (0.3 inlined `.body = ...toOwnedSlice(),` in the struct literal directly).
/// [`reroute_inline_binary_ops`] splices both captures into a delegation.
const INLINE_FETCH_BLOCK_PATTERN: &str = r#"(?s)requestBody;.*?"([^"]+)".*?Method\.([A-Z]+).*?\.body = body,\n    \};"#;

/// The volatile ` on <YYYY-MM-DD HH:MM:SS> UTC` suffix openapi2zig stamps into its `// <auto-generated>` header.
///
/// It is a wall-clock time, so the committed client would differ on every regen and fail `gen-specs-check`. We
/// strip just this suffix (keeping the stable `openapi2zig <version> (<commit>)` identity) so the output is
/// deterministic across runs of the same binary.
const GENERATED_TIMESTAMP_PATTERN: &str = r" on \d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2} UTC";

/// A `{any}` placeholder in a request URI's `print`.
///
/// openapi2zig writes one for a path parameter whose schema is a `$ref`, such as a `Filename`. Every such parameter
/// still reaches the function as a `[]const u8`, and `{any}` prints one as a list of byte values, so the request goes
/// to a path made of numbers. [`rewrite`] puts `{s}` back, which prints it as the text it is.
const URI_ANY_PLACEHOLDER_PATTERN: &str = r#"(uri_buf\.writer\.print\("[^"\n]*)\{any\}"#;

/// Return `true` if the `openapi2zig` binary is on `PATH`.
///
/// Upstream doesn't publish a `linux/arm64` release (see `.mise/config.zig.toml`).
#[must_use]
pub fn is_available() -> bool {
    Command::new("openapi2zig").arg("--version").output_checked().is_ok()
}

/// Invoke `openapi2zig` against the `OpenAPI` JSON intermediate, and post-process.
pub fn render(rest_json: &Path, raw_out: &Path) -> Result<String, Error> {
    run_openapi2zig(rest_json, raw_out)?;
    let raw = fs::read_to_string(raw_out)?;
    rewrite(&raw)
}

#[expect(
    clippy::single_call_fn,
    reason = "named helper; pairs with rewrite() as the two halves of render()",
)]
fn run_openapi2zig(rest_json: &Path, raw_out: &Path) -> Result<(), Error> {
    // `parent()` is `None` only for a root/prefix/empty path -- never for a real output file (it yields
    // `Some("")` for a bare filename, which `create_dir_all` treats as a no-op `Ok`), so the empty-path
    // fallback keeps this unconditional without a guard.
    fs::create_dir_all(raw_out.parent().unwrap_or_else(|| Path::new("")))?;
    // `status_checked` inherits stdio (so openapi2zig's `info:` lines still stream live) and turns both a
    // spawn failure and a non-zero exit into an `Error::Command` carrying the command line + status -- no
    // manual `status.success()` check, and a richer diagnostic than the old `ZigCodegen("exited with ...")`.
    let _: std::process::ExitStatus = Command::new("openapi2zig")
        .args([
            "generate",
            "--resource-wrappers",
            "none",
            "-i",
            &rest_json.display().to_string(),
            "-o",
            &raw_out.display().to_string(),
        ])
        .status_checked()?;
    Ok(())
}

/// Rewrite openapi2zig's output to funnel every request through the host import.
///
/// Replaces the shared request function's body with our extern-backed implementation, reroutes the inlined
/// binary operations through it, asserts no reachable `client.http.fetch` survived, and appends the
/// `extern fn js_rest_request` declaration. Everything else passes through verbatim.
#[expect(
    clippy::single_call_fn,
    reason = "named helper; pairs with run_openapi2zig() as the two halves of render()",
)]
fn rewrite(source: &str) -> Result<String, Error> {
    let out = replace_fn_body(source, SHARED_REQUEST_FN, REQUEST_RAW_BODY)?;
    let out = replace_fn_body(&out, EXTRA_HEADERS_REQUEST_FN, REQUEST_RAW_EXTRA_HEADERS_BODY)?;
    let out = replace_method_body(&out, CLIENT_STRUCT, "deinit", CLIENT_DEINIT_BODY)?;
    let out = reroute_inline_binary_ops(&out)?;
    let mut out = format_uri_parameters_as_text(&out)?;
    if out.contains("client.http.fetch") {
        return Err(Error::ZigCodegen(concat!(
            "openapi2zig output still contains a reachable `client.http.fetch` after rewriting ",
            "- an operation shape changed; it would attempt real HTTP from wasm. Verify the codegen.",
        ).into()));
    }
    out.push_str(JS_REST_REQUEST_EXTERN);
    // Strip openapi2zig's volatile header timestamp so the committed client stays byte-identical across regens.
    let out = Regex::new(GENERATED_TIMESTAMP_PATTERN)?.replace(&out, "").into_owned();
    Ok(out)
}

/// Return `source` with every `{any}` placeholder of a request URI's `print` written as `{s}`.
///
/// One pass replaces one `{any}` per `print`, so it repeats for a URI with several.
///
/// # Errors
///
/// Never in practice: only when the pattern, a constant, fails to compile.
pub fn format_uri_parameters_as_text(source: &str) -> Result<String, Error> {
    let uri_any = Regex::new(URI_ANY_PLACEHOLDER_PATTERN)?;
    let mut out = source.to_owned();
    while uri_any.is_match(&out) {
        out = uri_any.replace_all(&out, "$1{s}").into_owned();
    }
    Ok(out)
}

/// Return `source` with the body of the function named `name` replaced by `body`.
///
/// The function is found by name with `tree-sitter-zig` rather than by string-matching its body, so an openapi2zig
/// bump that reshuffles the implementation does not break the splice; a function that is gone is an error.
fn replace_fn_body(source: &str, name: &str, body: &str) -> Result<String, Error> {
    splice_fn_body(source, name, body, |root| {
        find_fn(root, source, name)
            .ok_or_else(|| Error::ZigCodegen(format!("{name} function not found in openapi2zig output")))
    })
}

/// Return `source` with the body of the method `name`, declared inside the top-level `container`, replaced by `body`.
///
/// Scoped to the container because method names repeat: every response type in the client has a `deinit` of its own.
#[expect(
    clippy::single_call_fn,
    reason = "named counterpart of replace_fn_body for methods; kept separate for the container lookup it adds",
)]
fn replace_method_body(source: &str, container: &str, name: &str, body: &str) -> Result<String, Error> {
    splice_fn_body(source, name, body, |root| {
        let declaration = find_top_level_const(root, source, container)?;
        find_fn(declaration, source, name)
            .ok_or_else(|| Error::ZigCodegen(format!("{container}.{name} not found in openapi2zig output")))
    })
}

/// Parse `source`, locate a function with `locate`, and splice `body` in place of that function's body.
fn splice_fn_body<F>(source: &str, name: &str, body: &str, locate: F) -> Result<String, Error>
where
    F: for<'tree> FnOnce(Node<'tree>) -> Result<Node<'tree>, Error>,
{
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_zig::LANGUAGE.into())?;
    let tree = parser
        .parse(source, None)
        .ok_or_else(|| Error::ZigCodegen("tree-sitter parse returned None".into()))?;

    let function = locate(tree.root_node())?;
    let old_body = function
        .child_by_field_name("body")
        .ok_or_else(|| Error::ZigCodegen(format!("{name} has no body field")))?;

    // 1024 is a comfortable upper bound for the replacement body + extern declaration the caller splices in; if
    // the additions ever exceed it the worst case is one extra reallocation, not a panic.
    let mut out = String::with_capacity(source.len().saturating_add(1024));
    // Indexing into `source` is safe here because tree-sitter byte offsets sit on UTF-8 boundaries by
    // construction (it tokenises a UTF-8 string and emits byte-aligned spans).
    #[expect(
        clippy::string_slice,
        reason = "tree-sitter byte offsets are UTF-8 boundary-aligned; we round-trip the source by splicing those spans",
    )]
    {
        out.push_str(&source[..old_body.start_byte()]);
        out.push_str(body.trim_end());
        out.push_str(&source[old_body.end_byte()..]);
    }
    Ok(out)
}

/// Reroute openapi2zig's inlined binary/text-body operations through the shared request function.
///
/// Since openapi2zig 0.3, an operation whose request body is not JSON/form
/// (e.g. `application/octet-stream`) does not delegate to
/// `requestRawWithContentType`; it inlines the whole
/// header-build + `std.Uri.parse` + `client.http.fetch` + `RawResponse`
/// dance directly (`src/generators/unified/api_generator.zig`'s `.binary`/
/// `.text` arm). That inlined `client.http.fetch` would try to reach the
/// network from wasm. We rewrite the inlined tail back into a single
/// `return requestRawWithContentType(...)` call so it funnels through the
/// host import like every other operation; the captured method and
/// content-type are preserved. The `rewrite` caller then asserts no
/// `client.http.fetch` survived, so an emission shape we don't recognise
/// fails loudly rather than silently emitting a real-HTTP path.
#[expect(
    clippy::single_call_fn,
    reason = "named helper called once by rewrite(); kept separate for the long comment + clear scope",
)]
fn reroute_inline_binary_ops(source: &str) -> Result<String, Error> {
    let block = Regex::new(INLINE_FETCH_BLOCK_PATTERN)?;
    Ok(
        block
            .replace_all(source, |caps: &regex::Captures<'_>| {
                format!(
                    r#"requestBody;

    return {SHARED_REQUEST_FN}(client, std.http.Method.{}, uri_buf.written(), payload, "{}");"#,
                    &caps[2], &caps[1],
                )
            })
            .into_owned(),
    )
}

/// Return the top-level `const <wanted> = ...` declaration, `pub` or not.
#[expect(
    clippy::single_call_fn,
    reason = "distinct tree-sitter lookup step, kept beside find_fn so the two searches read alike",
)]
fn find_top_level_const<'tree>(root: Node<'tree>, source: &str, wanted: &str) -> Result<Node<'tree>, Error> {
    let prefix = format!("const {wanted} =");
    let mut cursor = root.walk();
    #[expect(
        clippy::string_slice,
        reason = "tree-sitter byte spans are UTF-8 boundary-aligned by construction",
    )]
    root.children(&mut cursor)
        .find(|child| {
            let text = &source[child.start_byte()..child.end_byte()];
            text.strip_prefix("pub ").unwrap_or(text).starts_with(&prefix)
        })
        .ok_or_else(|| Error::ZigCodegen(format!("{wanted} declaration not found in openapi2zig output")))
}

/// Recursively return the first `function_declaration` whose `name` child matches `wanted`.
fn find_fn<'tree>(node: Node<'tree>, source: &str, wanted: &str) -> Option<Node<'tree>> {
    // Indexing into `source` is safe because tree-sitter node byte spans
    // are always UTF-8 boundary-aligned for a UTF-8 input.
    #[expect(
        clippy::string_slice,
        reason = "tree-sitter byte spans are UTF-8 boundary-aligned by construction",
    )]
    if node.kind() == "function_declaration"
        && let Some(name) = node.child_by_field_name("name")
        && &source[name.start_byte()..name.end_byte()] == wanted
    {
        return Some(node);
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if let Some(found) = find_fn(child, source, wanted) {
            return Some(found);
        }
    }
    None
}
