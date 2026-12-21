//! Linking a Flutter app's Windows plugins where Flutter looks for them, and the launcher doing it around its command.
#![cfg(test)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use command_error::CommandExt as _;
use et_int_mise_vswhere::{Error, PLUGIN_LIST, link_plugins, plugin_links_dir, windows_plugins};
use pretty_assertions::assert_eq;

/// An app under `dir` whose plugin list names one Windows plugin, `alpha`, returning the app and the plugin.
fn app_with_plugin(dir: &Path) -> (PathBuf, PathBuf) {
    let plugin = dir.join("pub").join("alpha");
    fs_err::create_dir_all(&plugin).unwrap();
    fs_err::write(plugin.join("marker"), "alpha").unwrap();
    let app = dir.join("app");
    fs_err::create_dir_all(&app).unwrap();
    let list = serde_json::json!({
        "plugins": {
            "windows": [{ "name": "alpha", "path": plugin.to_string_lossy() }],
            "macos": [{ "name": "beta", "path": "/nowhere" }],
        },
    });
    fs_err::write(app.join(PLUGIN_LIST), list.to_string()).unwrap();
    (app, plugin)
}

#[test]
fn the_list_gives_each_windows_plugin_and_its_directory() {
    let list = r#"{"plugins":{"windows":[{"name":"a","path":"/p/a"},{"name":"b","path":"/p/b"}]}}"#;
    assert_eq!(
        windows_plugins(list, Path::new("list")).unwrap(),
        [
            ("a".to_owned(), PathBuf::from("/p/a")),
            ("b".to_owned(), PathBuf::from("/p/b")),
        ],
    );
    assert_eq!(windows_plugins(r#"{"plugins":{}}"#, Path::new("list")).unwrap(), []);
    assert!(matches!(
        windows_plugins(r#"{"plugins":{"windows":[{"name":"a"}]}}"#, Path::new("list")),
        Err(Error::PluginList(_)),
    ));
    assert!(matches!(
        windows_plugins("not json", Path::new("list")),
        Err(Error::Json(_)),
    ));
}

#[test]
fn an_app_without_a_plugin_list_has_nothing_to_link() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(link_plugins(dir.path()).unwrap(), 0);
    assert!(!plugin_links_dir(dir.path()).exists());
}

#[test]
fn each_plugin_is_linked_once_and_anything_in_its_place_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (app, plugin) = app_with_plugin(dir.path());
    let marker = plugin_links_dir(&app).join("alpha").join("marker");

    assert_eq!(link_plugins(&app).unwrap(), 1);
    assert_eq!(fs_err::read_to_string(&marker).unwrap(), "alpha");
    assert_eq!(link_plugins(&app).unwrap(), 0);

    // A directory where the link belongs, as a copy of the plugin would leave, gives way to the link.
    let link = plugin_links_dir(&app).join("alpha");
    fs_err::remove_dir(&link)
        .or_else(|_| fs_err::remove_file(&link))
        .unwrap();
    fs_err::create_dir_all(&link).unwrap();
    fs_err::write(link.join("marker"), "stale").unwrap();
    assert_eq!(link_plugins(&app).unwrap(), 1);
    assert_eq!(fs_err::read_to_string(&marker).unwrap(), "alpha");
    assert_eq!(fs_err::read_to_string(plugin.join("marker")).unwrap(), "alpha");

    // So does a file, which neither way of removing a directory takes on Windows.
    fs_err::remove_dir(&link)
        .or_else(|_| fs_err::remove_file(&link))
        .unwrap();
    fs_err::write(&link, "stale").unwrap();
    assert_eq!(link_plugins(&app).unwrap(), 1);
    assert_eq!(fs_err::read_to_string(&marker).unwrap(), "alpha");
}

#[test]
fn the_launcher_links_the_plugins_again_and_reruns_a_command_that_removed_them() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _plugin) = app_with_plugin(dir.path());
    let msvc = dir.path().join("msvc");
    fs_err::create_dir_all(msvc.join("VC")).unwrap();
    let links = plugin_links_dir(&app);
    let runs = dir.path().join("runs");
    // The command counts its run, removes the links and fails, as Flutter does after a changed list.
    let script = dir.path().join("flutter.cmake");
    fs_err::write(
        &script,
        "file(APPEND \"${RUNS}\" \"run\\n\")\nfile(REMOVE_RECURSE \"${LINKS}\")\nmessage(FATAL_ERROR \"missing\")\n",
    )
    .unwrap();
    let mut runs_arg = OsString::from("-DRUNS=");
    runs_arg.push(&runs);
    let mut links_arg = OsString::from("-DLINKS=");
    links_arg.push(&links);
    let error = Command::new(env!("CARGO_BIN_EXE_et-int-mise-vswhere"))
        .arg(dir.path().join("pf"))
        .arg(&msvc)
        .arg(&app)
        .arg("cmake")
        .args([runs_arg, links_arg])
        .arg("-P")
        .arg(&script)
        .output_checked()
        .unwrap_err();
    // It ran twice, the second time after the launcher had made the links again for it, and failed both times.
    assert_eq!(fs_err::read_to_string(&runs).unwrap().lines().count(), 2);
    assert!(error.to_string().contains("missing"));
    assert!(!links.exists());
}
