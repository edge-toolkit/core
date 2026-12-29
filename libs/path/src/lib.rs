//! Path utilities shared across the workspace.
//!
//! Root-finding has two entry points: [`find_project_root`] (from an explicit start, used by the runtime
//! `edge_toolkit::config::get_project_root`) and [`find_project_root_from_manifest`] (from `CARGO_MANIFEST_DIR`, used
//! by build scripts). The path builders [`absolute_from`] and [`relative_path_from`] render POSIX-style paths for
//! `mise.toml` / `docker-compose.yaml` generation.
#![cfg_attr(feature = "docs", doc = "## Feature flags")]
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]
#![cfg_attr(docsrs, feature(doc_cfg))]

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

mod filename;

pub use self::filename::{Filename, FilenameError};

/// Marker file that identifies the repository root.
///
/// `.dprint.jsonc` is present at the root (and nowhere above it), so it is a reliable anchor.
const ROOT_MARKER: &str = ".dprint.jsonc";

/// Walk up from `start` to the first ancestor that contains `.dprint.jsonc`.
///
/// Falls back to `start` itself when no ancestor has the marker, mirroring the runtime helper's "use what we have"
/// behaviour.
#[must_use]
pub fn find_project_root(start: &Path) -> PathBuf {
    start
        .ancestors()
        .find(|dir| dir.join(ROOT_MARKER).is_file())
        .map_or_else(|| start.to_path_buf(), Path::to_path_buf)
}

/// Locate the repository root from a build script.
///
/// Reads `CARGO_MANIFEST_DIR` (which cargo sets for build scripts), so this is the single sanctioned use of that
/// variable, and every other read of it is banned. Outside a build script the variable is unset and this returns a
/// meaningless path; use [`find_project_root`] with an explicit start, or `edge_toolkit::config::get_project_root`,
/// instead.
#[must_use]
pub fn find_project_root_from_manifest() -> PathBuf {
    const CARGO_MANIFEST_DIR: &str = "CARGO_MANIFEST_DIR";
    let manifest = std::env::var(CARGO_MANIFEST_DIR).unwrap_or_default();
    find_project_root(Path::new(&manifest))
}

/// The cargo directives that point `var` at a repo-relative file and re-run when that file changes.
///
/// Separate from [`emit_repo_file_env`] so the directive text can be asserted: a build script's only channel to cargo
/// is stdout, and a typo in one of these strings is not a compile error -- cargo silently ignores a line it does not
/// recognise, and the `env!` that was supposed to read the variable fails much later, in a different crate, with no
/// mention of the build script that should have set it.
///
/// `repo_relative` is anchored to the repository root rather than to the calling crate, so the caller does not hardcode
/// its own depth below that root.
#[must_use]
pub fn repo_file_env_directives(var: &str, repo_relative: &str) -> [String; 3] {
    let path = find_project_root_from_manifest().join(repo_relative);
    [
        format!("cargo:rustc-env={var}={}", path.display()),
        "cargo:rerun-if-changed=build.rs".to_string(),
        format!("cargo:rerun-if-changed={}", path.display()),
    ]
}

/// From a build script: point `var` at a repo-relative file, and re-run when that file changes.
///
/// The whole of a build script whose only job is to hand a path to `include_str!`, which is otherwise the same four
/// lines wherever it appears -- locate the root, emit the var, declare the two rerun triggers -- and was duplicated
/// verbatim across the crates that embed the same committed data file.
#[expect(
    clippy::print_stdout,
    reason = "a build script's directives to cargo are its stdout; there is no other channel",
)]
pub fn emit_repo_file_env(var: &str, repo_relative: &str) {
    for directive in repo_file_env_directives(var, repo_relative) {
        println!("{directive}");
    }
}

/// Resolve `path` against `base` when relative, then lexically normalize it.
#[must_use]
pub fn absolute_from(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_path(path)
    } else {
        normalize_path(&base.join(path))
    }
}

/// Build a relative path from `from_dir` to `target`, always joined with `/`.
///
/// The result is rendered as a POSIX string regardless of host OS, because every caller writes it into generated
/// `mise.toml` / `docker-compose.yaml` output -- both of which expect forward-slash separators even on Windows.
///
/// A path cannot climb out of one root into another, so when the two start from different ones -- another Windows
/// drive, or a share such as `\\server\share` -- there is no relative path, and `target` is given whole instead, as
/// the platform spells it.
#[must_use]
pub fn relative_path_from(from_dir: &Path, target: &Path) -> String {
    let (from_dir, target) = (normalize_path(from_dir), normalize_path(target));
    if anchor(&from_dir) != anchor(&target) {
        return target.display().to_string();
    }
    let from_components = normal_components(&from_dir);
    let target_components = normal_components(&target);
    let common_len = from_components
        .iter()
        .zip(target_components.iter())
        .take_while(|(from, target)| from == target)
        .count();

    let mut parts: Vec<String> = Vec::new();
    for _ in common_len..from_components.len() {
        parts.push("..".to_string());
    }
    for component in target_components.iter().skip(common_len) {
        parts.push(component.to_string_lossy().into_owned());
    }

    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// The Windows prefix and the root that `path` starts from, which a relative path cannot cross.
fn anchor(path: &Path) -> Vec<Component<'_>> {
    path.components()
        .take_while(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
        .collect()
}

fn normal_components(path: &Path) -> Vec<OsString> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_os_string()),
            Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect()
}

/// Resolve the `.` and `..` components of `path` lexically, without consulting the filesystem.
fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::default();
    for component in path.components() {
        match component {
            // The root as the platform spells it, so a Windows path keeps one separator throughout.
            Component::Prefix(_) | Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let _popped = normalized.pop();
            }
            Component::Normal(value) => normalized.push(value),
        }
    }
    normalized
}
