//! Stands in for Visual Studio's `vswhere.exe` and `cmake.exe` in Flutter's Windows build, or lays the two out and runs
//! a command against them, by the name it runs under.

use std::env;
use std::io::{self, Write as _};
use std::process::{Command, ExitCode, ExitStatus};

use command_error::CommandExt as _;
use et_int_mise_vswhere::{
    Error, Launch, PROGRAM_FILES_X86, Persona, cmake_args, install, installation_beside, link_plugins, mise_cmake,
    ninja_script_path, persona, real_cmake, vswhere_json,
};

/// Does what the persona the binary runs as does.
#[expect(
    clippy::single_call_fn,
    reason = "the fallible body of main, kept apart so main can print its error",
)]
fn run() -> Result<(), Error> {
    let exe = env::current_exe()?;
    let args = env::args_os().skip(1);
    match persona(&exe) {
        Persona::Vswhere => {
            let json = vswhere_json(&installation_beside(&exe)?);
            io::stdout().write_all(json.as_bytes())?;
        }
        Persona::Cmake => {
            let cmake = real_cmake(&exe)?;
            let args = cmake_args(args, &ninja_script_path(&exe));
            let _status: ExitStatus = Command::new(cmake).args(args).status_checked()?;
        }
        Persona::Launcher => {
            let launch = Launch::parse(args)?;
            install(&launch.root, &launch.msvc, &exe, &mise_cmake()?)?;
            let app = &launch.app;
            let _linked: usize = link_plugins(app)?;
            let mut command = Command::new(&launch.program);
            let _command: &mut Command = command.args(&launch.args).env(PROGRAM_FILES_X86, &launch.root);
            // A changed plugin list makes Flutter delete every plugin link and make them again as symlinks, which
            // fails without the right to make one, after the list is written. Linked again, the command finds the list
            // unchanged and the links in place, so a second run is not a retry of the same failure.
            if let Err(error) = command.status_checked() {
                if link_plugins(app)? == 0 {
                    return Err(error.into());
                }
                let _status: ExitStatus = command.status_checked()?;
            }
        }
    }
    Ok(())
}

/// Runs, printing a failure as its message, which is what Flutter shows of it.
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _unreported: io::Result<()> = writeln!(io::stderr(), "et-int-mise-vswhere: {error}");
            ExitCode::FAILURE
        }
    }
}
