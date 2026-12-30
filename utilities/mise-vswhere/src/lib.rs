//! A Visual Studio installation for Flutter's Windows build, made of the portable MSVC toolchain and mise's `CMake`.
//!
//! Flutter builds a Windows app only through Visual Studio. It finds one by running `vswhere.exe` from under
//! `%ProgramFiles(x86)%`, takes the compiler from the `VC` directory of the installation vswhere names, then configures
//! the app with the `cmake.exe` bundled inside that installation, under the version's Visual Studio generator, and
//! builds it with the same `CMake`. The crate's one binary stands in for every piece of that, chosen by the name it
//! runs under:
//!
//! - as `vswhere.exe` it names one installation, the directory beside its own `Installer` directory;
//! - as `cmake.exe` it hands its arguments to mise's `CMake`, configuring with Ninja Multi-Config and the MSVC compiler
//!   on `PATH` in place of the Visual Studio generator, which needs `MSBuild` and Visual Studio's own build rules,
//!   neither of which the portable toolchain carries;
//! - under any other name it lays out both copies and the installation, whose `VC` directory is the portable MSVC's,
//!   then runs a command with `ProgramFiles(x86)` naming the layout, so the Flutter it runs finds them.
//!
//! The launcher also links the Windows plugins of the Flutter app it is given, as junctions. Flutter links each one
//! into the app's Windows project itself, but as a symlink, which Windows lets only an administrator or a machine in
//! Developer Mode make; Flutter keeps a link whose target is right, whatever kind it is, and a junction needs neither.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{io, iter};

use command_error::CommandExt as _;

/// The environment variable Flutter finds `vswhere.exe` under, as its `Microsoft Visual Studio\Installer` directory.
pub const PROGRAM_FILES_X86: &str = "ProgramFiles(x86)";

/// The generator the `CMake` stand-in configures with, in place of the Visual Studio one Flutter asks for.
///
/// Multi-config, as Visual Studio's is: Flutter builds with `--config Debug` and then looks for the app under the
/// configuration's own directory, which a single-config generator would not make.
pub const GENERATOR: &str = "Ninja Multi-Config";

/// The Visual Studio version the installation reports, 17 for Visual Studio 2022.
///
/// Flutter takes the generator's name from its major version, which the `CMake` stand-in replaces whatever it is.
const VERSION: &str = "17.14.0.0";

/// The `CMake` script telling Ninja what Visual Studio's generator does for a Flutter build.
///
/// A configure loads it at its first `project()`.
pub const NINJA_SCRIPT: &str = include_str!("ninja.cmake");

/// The file in a Flutter app that lists its plugins for each platform, as `flutter pub get` writes it.
pub const PLUGIN_LIST: &str = ".flutter-plugins-dependencies";

/// Errors raised by `et-int-mise-vswhere`.
#[derive(Debug, thiserror::Error)]
#[expect(
    clippy::error_impl_error,
    clippy::exhaustive_enums,
    reason = "internal crate (no SemVer) with one error type: `Error` names it, and new variants land with their change"
)]
pub enum Error {
    #[error(transparent)]
    Command(#[from] command_error::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// The app's plugin list names a Windows plugin without a name or a path.
    #[error("{} lists a Windows plugin without a name and a path", .0.display())]
    PluginList(PathBuf),
    /// The vswhere stand-in was run from a path with no installer directory around it.
    #[error("{} is not inside a Visual Studio Installer directory", .0.display())]
    Layout(PathBuf),
    #[error("usage: et-int-mise-vswhere <root> <msvc> <app> <program> [<argument>...]")]
    Usage,
}

/// What one copy of the binary stands in for, by the name it runs under.
#[expect(
    clippy::exhaustive_enums,
    reason = "internal crate (no SemVer); the binary matches every persona"
)]
#[derive(Debug, Eq, PartialEq)]
pub enum Persona {
    /// `vswhere.exe`, naming the installation.
    Vswhere,
    /// `cmake.exe`, configuring and building with Ninja.
    Cmake,
    /// Any other name: lay out the installation, then run a command against it.
    Launcher,
}

/// The persona of the binary at [`Path`] `exe`, from its file name with any extension, in any case.
#[must_use]
pub fn persona(exe: &Path) -> Persona {
    let stem = exe.file_stem().map(|name| name.to_string_lossy().to_ascii_lowercase());
    match stem.as_deref() {
        Some("vswhere") => Persona::Vswhere,
        Some("cmake") => Persona::Cmake,
        _ => Persona::Launcher,
    }
}

/// Where Flutter runs `vswhere.exe` from, with `ProgramFiles(x86)` set to `root`.
#[must_use]
pub fn vswhere_path(root: &Path) -> PathBuf {
    root.join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe")
}

/// The installation the layout under `root` holds, beside the installer directory.
#[must_use]
pub fn installation_path(root: &Path) -> PathBuf {
    root.join("Microsoft Visual Studio").join("Portable")
}

/// Where Flutter runs `CMake` from, inside `installation`.
#[must_use]
pub fn cmake_path(installation: &Path) -> PathBuf {
    [
        "Common7",
        "IDE",
        "CommonExtensions",
        "Microsoft",
        "CMake",
        "CMake",
        "bin",
        "cmake.exe",
    ]
    .iter()
    .fold(installation.to_path_buf(), |path, part| path.join(part))
}

/// Where the layout keeps [`NINJA_SCRIPT`]: beside the `CMake` stand-in at `cmake`.
#[must_use]
pub fn ninja_script_path(cmake: &Path) -> PathBuf {
    cmake.with_file_name("ninja.cmake")
}

/// Where the layout records the real `CMake`'s path: beside the `CMake` stand-in at `cmake`.
///
/// The stand-in reads it there rather than searching `PATH`, where it would find itself first.
#[must_use]
pub fn real_cmake_record(cmake: &Path) -> PathBuf {
    cmake.with_file_name("cmake.real")
}

/// The `CMake` mise provides, as `mise which` names it.
pub fn mise_cmake() -> Result<PathBuf, Error> {
    let output = Command::new("mise").args(["which", "cmake"]).output_checked()?;
    Ok(PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
}

/// The real `CMake` the stand-in at `cmake` hands its arguments to, as the layout recorded it.
pub fn real_cmake(cmake: &Path) -> Result<PathBuf, Error> {
    let recorded = fs_err::read_to_string(real_cmake_record(cmake))?;
    Ok(PathBuf::from(recorded.trim()))
}

/// The installation a vswhere stand-in at `vswhere` names: the one beside its installer directory.
pub fn installation_beside(vswhere: &Path) -> Result<PathBuf, Error> {
    vswhere
        .parent()
        .and_then(Path::parent)
        .map(|dir| dir.join("Portable"))
        .ok_or_else(|| Error::Layout(vswhere.to_path_buf()))
}

/// What vswhere prints for `-format json`: `installation`, complete, with every workload Flutter asks after.
///
/// The stand-in ignores the arguments that filter the list, since its one installation is the one wanted.
#[must_use]
pub fn vswhere_json(installation: &Path) -> String {
    serde_json::json!([{
        "instanceId": "et-portable-msvc",
        "installationPath": installation.to_string_lossy(),
        "installationVersion": VERSION,
        "displayName": "Portable MSVC",
        "isComplete": true,
        "isLaunchable": true,
        "isRebootRequired": false,
        "isPrerelease": false,
        "catalog": { "productDisplayVersion": VERSION },
    }])
    .to_string()
}

/// The arguments for the real `CMake`, given those Flutter passed the stand-in.
///
/// A Visual Studio generator becomes [`GENERATOR`] with `cl` as the C and C++ compiler, which Ninja would otherwise
/// choose from whatever is first on `PATH`, and the script at `ninja_script` loaded at the first `project()`; the `-A`
/// platform, which only Visual Studio's generators take, is dropped; and the `INSTALL` target is spelled `install`, as
/// Ninja names it. Every other argument passes as it is.
pub fn cmake_args<I>(args: I, ninja_script: &Path) -> Vec<OsString>
where
    I: IntoIterator<Item = OsString>,
{
    let mut includes = OsString::from("-DCMAKE_PROJECT_TOP_LEVEL_INCLUDES=");
    includes.push(ninja_script);
    let mut out = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-G") => match args.next() {
                Some(generator) if generator.to_string_lossy().starts_with("Visual Studio") => {
                    out.extend(
                        ["-G", GENERATOR, "-DCMAKE_C_COMPILER=cl", "-DCMAKE_CXX_COMPILER=cl"].map(OsString::from),
                    );
                    out.push(includes.clone());
                }
                generator => out.extend(iter::once(arg).chain(generator)),
            },
            Some("-A") => {
                let _platform: Option<OsString> = args.next();
            }
            Some("--target") => {
                let target = args.next().map(|name| {
                    if name == "INSTALL" {
                        OsString::from("install")
                    } else {
                        name
                    }
                });
                out.extend(iter::once(arg).chain(target));
            }
            _ => out.push(arg),
        }
    }
    out
}

/// A launcher's command line: the layout's root, the portable MSVC it lends, the app, and the command to run.
#[expect(
    clippy::exhaustive_structs,
    reason = "internal crate (no SemVer); the binary reads every field"
)]
#[derive(Debug, Eq, PartialEq)]
pub struct Launch {
    /// The directory `ProgramFiles(x86)` names, made absolute.
    pub root: PathBuf,
    /// The portable MSVC whose `VC` directory the installation lends.
    pub msvc: PathBuf,
    /// The Flutter app whose Windows plugins are linked, made absolute.
    pub app: PathBuf,
    /// The command to run.
    pub program: OsString,
    /// The command's arguments.
    pub args: Vec<OsString>,
}

impl Launch {
    /// Reads `<root> <msvc> <app> <program> [<argument>...]`.
    pub fn parse<I>(args: I) -> Result<Self, Error>
    where
        I: IntoIterator<Item = OsString>,
    {
        let mut args = args.into_iter();
        let (Some(root), Some(msvc), Some(app), Some(program)) = (args.next(), args.next(), args.next(), args.next())
        else {
            return Err(Error::Usage);
        };
        Ok(Self {
            root: std::path::absolute(root)?,
            msvc: std::path::absolute(msvc)?,
            app: std::path::absolute(app)?,
            program,
            args: args.collect(),
        })
    }
}

/// Lays out the installation under `root` around copies of `exe`, handing the build to the `CMake` at `cmake`.
///
/// The copies are its vswhere and its `CMake`, with [`NINJA_SCRIPT`] and the record of `cmake` beside that, and its
/// `VC` directory points at the one in `msvc`. Each run copies the binary again and re-points `VC`, so a rebuilt stand-
/// in or a moved toolchain takes effect.
pub fn install(root: &Path, msvc: &Path, exe: &Path, cmake: &Path) -> Result<(), Error> {
    let installation = installation_path(root);
    let stand_in = cmake_path(&installation);
    for copy in [vswhere_path(root), stand_in.clone()] {
        if let Some(dir) = copy.parent() {
            fs_err::create_dir_all(dir)?;
        }
        let _bytes: u64 = fs_err::copy(exe, &copy)?;
    }
    fs_err::write(ninja_script_path(&stand_in), NINJA_SCRIPT)?;
    fs_err::write(real_cmake_record(&stand_in), cmake.to_string_lossy().as_bytes())?;
    let vc_dir = installation.join("VC");
    if fs_err::symlink_metadata(&vc_dir).is_ok() {
        unlink_dir(&vc_dir)?;
    }
    link_dir(&std::path::absolute(msvc.join("VC"))?, &vc_dir)?;
    Ok(())
}

/// Where Flutter looks for the link to each Windows plugin of the app at `app`.
#[must_use]
pub fn plugin_links_dir(app: &Path) -> PathBuf {
    ["windows", "flutter", "ephemeral", ".plugin_symlinks"]
        .iter()
        .fold(app.to_path_buf(), |path, part| path.join(part))
}

/// Each Windows plugin the plugin list `list` names, read from the file `file`, as its name and its directory.
pub fn windows_plugins(list: &str, file: &Path) -> Result<Vec<(String, PathBuf)>, Error> {
    let json: serde_json::Value = serde_json::from_str(list)?;
    let field =
        |value: &serde_json::Value, key: &str| value.get(key).and_then(serde_json::Value::as_str).map(str::to_owned);
    json.get("plugins")
        .and_then(|plugins| plugins.get("windows"))
        .and_then(serde_json::Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|plugin| match (field(plugin, "name"), field(plugin, "path")) {
            (Some(name), Some(path)) => Ok((name, PathBuf::from(path))),
            _ => Err(Error::PluginList(file.to_path_buf())),
        })
        .collect()
}

/// Links each Windows plugin of the Flutter app at `app` where Flutter looks for it, returning how many links it made.
///
/// A link already pointing at its plugin is kept, and anything else in its place is replaced. An app with no plugin
/// list yet has nothing to link.
pub fn link_plugins(app: &Path) -> Result<usize, Error> {
    let file = app.join(PLUGIN_LIST);
    if !file.is_file() {
        return Ok(0);
    }
    let plugins = windows_plugins(&fs_err::read_to_string(&file)?, &file)?;
    let dir = plugin_links_dir(app);
    fs_err::create_dir_all(&dir)?;
    let mut made = 0_usize;
    for (name, target) in plugins {
        let link = dir.join(name);
        let target = std::path::absolute(target)?;
        let current = fs_err::canonicalize(&link).ok();
        if current.is_some() && current == fs_err::canonicalize(&target).ok() {
            continue;
        }
        if fs_err::symlink_metadata(&link).is_ok() {
            unlink_dir(&link)
                .or_else(|_| fs_err::remove_dir_all(&link))
                .or_else(|_| fs_err::remove_file(&link))?;
        }
        link_dir(&target, &link)?;
        made = made.saturating_add(1);
    }
    Ok(made)
}

/// Points the directory `link` at `target`: a junction on Windows, which needs no privilege, unlike a symlink.
#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    junction::create(target, link)
}

/// Points the directory `link` at `target`.
#[cfg(not(windows))]
fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Removes the link `link_dir` made, leaving what it points at.
#[cfg(windows)]
fn unlink_dir(link: &Path) -> io::Result<()> {
    fs_err::remove_dir(link)
}

/// Removes the link `link_dir` made, leaving what it points at.
#[cfg(not(windows))]
fn unlink_dir(link: &Path) -> io::Result<()> {
    fs_err::remove_file(link)
}
