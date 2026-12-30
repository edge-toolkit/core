//! The vswhere stand-in: which persona a name picks, where the layout puts each piece, and what vswhere reports.
#![cfg(test)]

use std::path::Path;

use et_int_mise_vswhere::{
    Error, Persona, cmake_path, installation_beside, installation_path, persona, vswhere_json, vswhere_path,
};
use pretty_assertions::assert_eq;

#[test]
fn each_name_picks_its_persona() {
    assert_eq!(persona(Path::new("C:/x/vswhere.exe")), Persona::Vswhere);
    assert_eq!(persona(Path::new("/x/VSWHERE")), Persona::Vswhere);
    assert_eq!(persona(Path::new("C:/x/CMake.EXE")), Persona::Cmake);
    assert_eq!(persona(Path::new("/x/et-int-mise-vswhere")), Persona::Launcher);
    assert_eq!(persona(Path::new("")), Persona::Launcher);
}

#[test]
fn vswhere_names_the_installation_beside_its_installer() {
    let root = Path::new("/pf");
    let vswhere = vswhere_path(root);
    assert_eq!(vswhere, Path::new("/pf/Microsoft Visual Studio/Installer/vswhere.exe"));
    assert_eq!(installation_beside(&vswhere).unwrap(), installation_path(root));
    assert!(matches!(
        installation_beside(Path::new("vswhere.exe")),
        Err(Error::Layout(_)),
    ));
    assert_eq!(
        cmake_path(Path::new("/vs")),
        Path::new("/vs/Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe"),
    );
}

#[test]
fn vswhere_reports_one_complete_installation() {
    let json: serde_json::Value = serde_json::from_str(&vswhere_json(Path::new("/vs"))).unwrap();
    let installation = &json[0];
    assert_eq!(installation["installationPath"], "/vs");
    assert_eq!(installation["installationVersion"], "17.14.0.0");
    assert_eq!(installation["isComplete"].as_bool(), Some(true));
    assert_eq!(installation["isRebootRequired"].as_bool(), Some(false));
    assert_eq!(json.as_array().map(Vec::len), Some(1));
}
