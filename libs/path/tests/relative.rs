//! Covers `relative_path_from`'s edge cases: paths that normalise to the same components, and paths on two roots.
//!
//! Every other caller in the repo passes a target below or beside `from_dir`, so the branch that has nothing
//! to join is only reachable from a test. It has to render as the current-directory component rather than the
//! empty string: the result is written verbatim into generated `mise.toml` / `docker-compose.yaml` output,
//! where an empty path is not a directory reference at all.
#![cfg(test)]

use std::path::{Component, Path};

use et_path::relative_path_from;
use pretty_assertions::assert_eq;

/// What the function must render when there is nothing to join.
///
/// Spelled through the path component rather than as a bare string, so the expectation says which path
/// element is meant instead of repeating the character the rendering happens to use.
fn current_dir() -> String {
    Component::CurDir.as_os_str().to_string_lossy().into_owned()
}

#[test]
fn identical_paths_render_as_the_current_directory() {
    let dir = Path::new("/workspace/services/ws-server");
    assert_eq!(relative_path_from(dir, dir), current_dir());
}

#[test]
fn paths_differing_only_in_normalisation_still_render_as_the_current_directory() {
    // Interior `.` and `..` segments are normalised away before the comparison, so these two spellings of one
    // directory take the same branch as the literally-identical pair above.
    let from = Path::new("/workspace/services/ws-server");
    let target = Path::new("/workspace/services/modules/../ws-server");
    assert_eq!(relative_path_from(from, target), current_dir());
}

#[test]
fn a_target_below_the_base_still_renders_its_suffix() {
    // The neighbouring case, kept here so the empty-parts branch is not asserted in isolation: a real
    // relative path must still come back joined with forward slashes on every host.
    let from = Path::new("/workspace");
    let target = Path::new("/workspace/services/ws-server");
    assert_eq!(relative_path_from(from, target), "services/ws-server");
}

/// A target on another root -- a Windows share, or another drive -- has no relative path, so it is given whole.
///
/// A scenario kept on a file share is generated into a deployment on a local drive, so its modules sit under
/// `\\server\share` and the deployment does not; a path between the two would have to climb out of one root into the
/// other, and the one built from their names alone named the share's directories under the deployment's drive.
#[test]
fn a_target_on_another_root_is_given_whole() {
    #[cfg(windows)]
    let (from, targets) = (
        r"C:\deployments\mine",
        [r"\\server\share\scenarios\mine", r"D:\scenarios\mine"],
    );
    // A POSIX path has the one root, so a target with none is the only one on another.
    #[cfg(unix)]
    let (from, targets) = ("/deployments/mine", ["scenarios/mine"]);
    for target in targets {
        assert_eq!(relative_path_from(Path::new(from), Path::new(target)), target);
    }
}
