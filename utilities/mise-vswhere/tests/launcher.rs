//! The launcher: its command line, the layout it makes, and the command it runs against that layout.
#![cfg(test)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use command_error::CommandExt as _;
use et_int_mise_vswhere::{
    Error, Launch, cmake_path, install, installation_path, ninja_script_path, real_cmake, vswhere_path,
};
use pretty_assertions::assert_eq;

/// The built binary.
const BINARY: &str = env!("CARGO_BIN_EXE_et-int-mise-vswhere");

/// A portable MSVC under `dir` with nothing in it but its `VC` directory, whose `marker` file holds `marker`.
fn portable_msvc(dir: &Path, marker: &str) -> PathBuf {
    let msvc = dir.join("msvc");
    fs_err::create_dir_all(msvc.join("VC")).unwrap();
    fs_err::write(msvc.join("VC").join("marker"), marker).unwrap();
    msvc
}

#[test]
fn a_launch_takes_a_root_a_toolchain_an_app_and_a_command() {
    let args = ["root", "msvc", "app", "flutter.bat", "build", "windows"].map(OsString::from);
    let launch = Launch::parse(args).unwrap();
    assert!(launch.root.is_absolute());
    assert!(launch.root.ends_with("root"));
    assert!(launch.msvc.ends_with("msvc"));
    assert!(launch.app.is_absolute());
    assert!(launch.app.ends_with("app"));
    assert_eq!(launch.program, "flutter.bat");
    assert_eq!(launch.args, ["build", "windows"].map(OsString::from));
    assert!(matches!(
        Launch::parse(["root", "msvc", "app"].map(OsString::from)),
        Err(Error::Usage),
    ));
}

#[test]
fn install_lays_out_both_stand_ins_and_lends_the_toolchain_again_each_time() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("pf");
    let first = portable_msvc(&dir.path().join("first"), "first");
    let second = portable_msvc(&dir.path().join("second"), "second");

    install(&root, &first, Path::new(BINARY), Path::new("/first/cmake")).unwrap();
    let installation = installation_path(&root);
    let stand_in = cmake_path(&installation);
    let vc_marker = installation.join("VC").join("marker");
    assert!(vswhere_path(&root).is_file());
    assert!(stand_in.is_file());
    assert!(ninja_script_path(&stand_in).is_file());
    assert_eq!(real_cmake(&stand_in).unwrap(), Path::new("/first/cmake"));
    assert_eq!(fs_err::read_to_string(&vc_marker).unwrap(), "first");

    install(&root, &second, Path::new(BINARY), Path::new("/second/cmake")).unwrap();
    assert_eq!(real_cmake(&stand_in).unwrap(), Path::new("/second/cmake"));
    assert_eq!(fs_err::read_to_string(&vc_marker).unwrap(), "second");
    assert_eq!(
        fs_err::read_to_string(first.join("VC").join("marker")).unwrap(),
        "first",
    );
}

#[test]
fn the_launcher_runs_its_command_against_the_layout_it_made() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("pf");
    let msvc = portable_msvc(dir.path(), "msvc");
    // The command is the vswhere the launcher has just laid out, so its output proves both the layout and the run.
    let output = Command::new(BINARY)
        .arg(&root)
        .arg(&msvc)
        .arg(dir.path())
        .arg(vswhere_path(&root))
        .args(["-format", "json", "-latest"])
        .output_checked()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let reported = PathBuf::from(json[0]["installationPath"].as_str().unwrap());
    assert_eq!(reported, installation_path(&root));
}

#[test]
fn the_launcher_without_a_command_says_how_it_is_used() {
    let error = Command::new(BINARY).arg("root").output_checked().unwrap_err();
    assert!(error.to_string().contains("usage:"));
}
