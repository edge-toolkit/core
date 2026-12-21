//! The `CMake` stand-in: how it rewrites Flutter's arguments, which `CMake` it hands them to, and the handover.
#![cfg(test)]

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

use command_error::CommandExt as _;
use et_int_mise_vswhere::{GENERATOR, NINJA_SCRIPT, cmake_args, mise_cmake, ninja_script_path, real_cmake_record};
use pretty_assertions::assert_eq;

/// Every argument as an owned OS string.
fn owned(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// The arguments for the real `CMake`, with the Ninja script at `/vs/ninja.cmake`.
fn rewritten(args: &[&str]) -> Vec<OsString> {
    cmake_args(owned(args), Path::new("/vs/ninja.cmake"))
}

#[test]
fn a_visual_studio_configure_becomes_ninja_with_cl() {
    let args = [
        "-S",
        "src",
        "-B",
        "build",
        "-G",
        "Visual Studio 17 2022",
        "-A",
        "x64",
        "-DX=1",
    ];
    let expected = [
        "-S",
        "src",
        "-B",
        "build",
        "-G",
        GENERATOR,
        "-DCMAKE_C_COMPILER=cl",
        "-DCMAKE_CXX_COMPILER=cl",
        "-DCMAKE_PROJECT_TOP_LEVEL_INCLUDES=/vs/ninja.cmake",
        "-DX=1",
    ];
    assert_eq!(rewritten(&args), owned(&expected));
}

#[test]
fn a_build_installs_through_ninjas_install_target() {
    let args = [
        "--build",
        "build",
        "--config",
        "Debug",
        "--target",
        "INSTALL",
        "--verbose",
    ];
    assert_eq!(
        rewritten(&args),
        owned(&[
            "--build",
            "build",
            "--config",
            "Debug",
            "--target",
            "install",
            "--verbose",
        ]),
    );
    assert_eq!(rewritten(&["--target", "all"]), owned(&["--target", "all"]));
}

#[test]
fn other_generators_and_trailing_flags_pass_as_they_are() {
    assert_eq!(rewritten(&["-G", "Ninja"]), owned(&["-G", "Ninja"]));
    assert_eq!(rewritten(&["-G"]), owned(&["-G"]));
    assert_eq!(rewritten(&["--target"]), owned(&["--target"]));
    assert_eq!(rewritten(&["-A"]), owned(&[]));
}

#[test]
fn the_ninja_script_sits_beside_the_stand_in() {
    assert_eq!(
        ninja_script_path(Path::new("/vs/bin/cmake.exe")),
        Path::new("/vs/bin/ninja.cmake"),
    );
    assert!(NINJA_SCRIPT.contains("function(target_link_libraries target)"));
    assert!(NINJA_SCRIPT.contains("function(add_custom_command)"));
    assert!(NINJA_SCRIPT.contains("cmake_language(DEFER CALL install_debug_runtime)"));
}

#[test]
fn the_real_cmake_is_recorded_beside_the_stand_in_and_is_mises() {
    assert_eq!(
        real_cmake_record(Path::new("/vs/bin/cmake.exe")),
        Path::new("/vs/bin/cmake.real"),
    );
    let cmake = mise_cmake().unwrap();
    assert!(cmake.is_file());
    assert_eq!(cmake.file_stem().unwrap(), "cmake");
}

#[test]
fn the_stand_in_hands_over_to_the_real_cmake() {
    let dir = tempfile::tempdir().unwrap();
    let stand_in = dir.path().join("cmake.exe");
    let _bytes: u64 = fs_err::copy(env!("CARGO_BIN_EXE_et-int-mise-vswhere"), &stand_in).unwrap();

    // Before the layout records a real CMake, the stand-in says which record it was missing.
    let error = Command::new(&stand_in).arg("--version").output_checked().unwrap_err();
    assert!(error.to_string().contains("cmake.real"));

    let cmake = mise_cmake().unwrap();
    fs_err::write(real_cmake_record(&stand_in), cmake.to_string_lossy().as_bytes()).unwrap();
    let output = Command::new(&stand_in).arg("--version").output_checked().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("cmake version"));
}
