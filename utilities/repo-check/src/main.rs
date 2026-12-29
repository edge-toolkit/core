//! Repository-wide checks that no file-at-a-time linter can do.
//!
//! The repo's linters each read one file and judge it alone. That covers almost everything this repo wants to enforce,
//! and a rule belongs there whenever it can be written there. What is left over is the small set of questions whose
//! answer lives in the object database or the commit graph, or comes from running another tool and judging its result,
//! and this binary is where those go.
//!
//! Every check runs rather than stopping at the first failure, so one run reports the whole picture instead of
//! revealing the next problem only after the previous one is fixed.

use std::process::Command;

use command_error::CommandExt as _;

mod checks_md;
mod commit_hashes;
mod error;
mod typos_ignores;

use self::error::Error;

/// The argument that skips the checks a shallow clone cannot answer, which otherwise fail there.
const ALLOW_SHALLOW: &str = "--allow-shallow";

/// Every path git tracks, which is the same set the external analyzers see.
#[expect(
    clippy::single_call_fn,
    reason = "shared input every check reads; kept separate from any one of them",
)]
fn tracked_files() -> Result<Vec<String>, Error> {
    let listing = Command::new("git").args(["ls-files", "-z"]).output_checked()?;
    let text = String::from_utf8(listing.stdout)?;
    Ok(
        text.split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

#[expect(
    clippy::print_stdout,
    reason = "an error that stopped a check is one of the tool's findings, which go to stdout",
)]
fn main() -> Result<(), Error> {
    let allow_shallow = std::env::args().skip(1).any(|arg| arg == ALLOW_SHALLOW);
    let files = tracked_files()?;
    let mut failures = 0_usize;
    for outcome in [
        checks_md::run(allow_shallow),
        commit_hashes::run(&files),
        typos_ignores::run(),
    ] {
        let found = outcome.unwrap_or_else(|error| {
            println!("repo-check: a check could not finish: {error}");
            1
        });
        failures = failures.saturating_add(found);
    }
    if failures == 0 {
        return Ok(());
    }
    Err(Error::Failures(failures))
}
