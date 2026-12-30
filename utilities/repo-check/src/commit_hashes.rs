//! Rejects a commit hash written into a tracked file when this repository's history has no such commit.
//!
//! The repo's workaround rules ask every papered-over failure to record the commit it was observed on, so hashes
//! accumulate in comments across configs, Dockerfiles, workflows and prose. A hash is only evidence while it resolves:
//! once it does not, the reader cannot tell whether the note describes something real, and the pointer costs more than
//! it gives.
//!
//! A hash that fails here is usually a pull request's commit. Pull requests merge by squash, so a commit written down
//! while a branch was in flight is never on `main`. GitHub keeps serving it, so a link to it still resolves, but a
//! clone of the repository does not have it, and on its own it says nothing about where it was seen. A commit URL is
//! therefore accepted when its paragraph also cites the GitHub Actions job run the failure was seen on: the commit
//! says which code failed, and the job, whose page shows that commit only in its title, says where and how.
//!
//! Membership is decided by `git rev-list`, which is reachability from a ref, and deliberately not by asking
//! whether the object exists. The two differ exactly where it matters: a workstation that once fetched a pull request
//! keeps those objects long after the branch is deleted, so `git cat-file` still answers `commit` for a hash that a
//! fresh clone cannot resolve at any depth. Judging by object presence therefore passes locally and fails on CI, which
//! is the wrong way round for a check whose whole job is to be trustworthy about what a reader will find.
//!
//! A hash is checked written bare or as a commit URL of the repository `origin` names. Two shapes are deliberately not
//! checked. A commit URL of any other repository names a commit of that repository. A hash written as a quoted string
//! value is a pin some code consumes -- an upstream revision, a gist revision -- and naming a foreign object is the
//! whole point of it. Both would otherwise fail here for being exactly what they are meant to be. A file another
//! tool writes to pin its own revisions, such as Flutter's `.metadata`, is skipped whole for the same reason: every
//! hash in it names a commit of that tool, and it writes some of them unquoted.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use command_error::CommandExt as _;
use fs_err as fs;
use regex::Regex;

use crate::error::Error;

/// Where every GitHub repository's web pages start, before its `owner/repo`.
const GITHUB: &str = "https://github.com/";

/// Marks a hash written as a commit's web URL, of this repository or another.
const URL_MARKER: &str = "/commit/";

/// What a reader does about a reported commit, before the `owner/repo` its job URL names.
const REMEDY_START: &str = concat!(
    "    a pull request's commits never reach main; write the commit as a URL and, in the same paragraph,\n",
    "    cite the job run it was seen on: https://github.com/",
);

/// The rest of [`REMEDY_START`], after the `owner/repo`.
const REMEDY_END: &str = concat!(
    "/actions/runs/<run-id>/job/<job-id>\n",
    "    for something seen outside CI, cite the commit its pull request merged as on main instead",
);

/// The names of files that pin another tool's revisions, whose hashes are all that tool's commits.
const FOREIGN_PIN_FILES: &[&str] = &[".metadata"];

/// Where one hash was written, so a failure can name the line a reader has to edit.
struct Site {
    path: String,
    line: usize,
}

/// How a hash is written, which decides whether and when it is checked.
enum Shape {
    /// Written bare, always checked.
    Bare,
    /// A commit URL of this repository, checked unless its paragraph cites a job run.
    OwnUrl,
    /// A commit URL of another repository, or a quoted pin, never checked.
    Foreign,
}

/// Which [`Shape`] the hash at `start..end` of `line` is written in.
///
/// `own_url` is this repository's commit URL up to the hash, `https://github.com/<owner>/<repo>/commit/`, in lower
/// case, since GitHub names a repository in any case; a commit URL ending any other way names another repository.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the scan; kept separate for readability"
)]
fn shape(line: &str, start: usize, end: usize, own_url: &str) -> Shape {
    let before = line.get(..start).unwrap_or_default();
    let after = line.get(end..).unwrap_or_default();
    if before.ends_with(URL_MARKER) {
        return if before.to_ascii_lowercase().ends_with(own_url) {
            Shape::OwnUrl
        } else {
            Shape::Foreign
        };
    }
    let quoted = before.ends_with('"') && after.starts_with('"');
    if quoted { Shape::Foreign } else { Shape::Bare }
}

/// Whether `line` holds nothing but whitespace and comment markers, which ends a paragraph.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the scan; kept separate for readability"
)]
fn ends_paragraph(line: &str) -> bool {
    line.trim_start_matches(|mark: char| mark.is_whitespace() || "#/*;-!".contains(mark))
        .is_empty()
}

/// For each line, whether the paragraph it belongs to cites a job run.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the scan; kept separate for readability"
)]
fn job_cited(lines: &[&str], job: &Regex) -> Vec<bool> {
    let mut cited = vec![false; lines.len()];
    let mut start = 0;
    for end in 0..=lines.len() {
        if lines.get(end).is_none_or(|line| ends_paragraph(line)) {
            let any = lines
                .get(start..end)
                .unwrap_or_default()
                .iter()
                .any(|line| job.is_match(line));
            cited.get_mut(start..end).unwrap_or_default().fill(any);
            start = end.saturating_add(1);
        }
    }
    cited
}

/// Every hash in the tracked set naming a commit of this repository, mapped to the places it is written.
///
/// A commit URL whose paragraph cites a job run is left out: the pair is the citation `run` would ask for.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the scan; kept separate for readability"
)]
fn collect(files: &[String], own_url: &str, job: &Regex) -> Result<BTreeMap<String, Vec<Site>>, Error> {
    let pattern = Regex::new(r"\b[0-9a-f]{40}\b")?;
    let mut found: BTreeMap<String, Vec<Site>> = BTreeMap::new();
    for path in files {
        let name = Path::new(path).file_name().and_then(OsStr::to_str);
        if name.is_some_and(|name| FOREIGN_PIN_FILES.contains(&name)) {
            continue;
        }
        // A file that does not read as UTF-8 is binary, and carries no prose to check.
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        let cited = job_cited(&lines, job);
        for (offset, line) in lines.iter().enumerate() {
            for hit in pattern.find_iter(line) {
                let paired = cited.get(offset).copied().unwrap_or_default();
                match shape(line, hit.start(), hit.end(), own_url) {
                    Shape::Foreign => continue,
                    Shape::OwnUrl if paired => continue,
                    Shape::OwnUrl | Shape::Bare => {}
                }
                let site = Site {
                    path: path.clone(),
                    line: offset.saturating_add(1),
                };
                found.entry(hit.as_str().to_owned()).or_default().push(site);
            }
        }
    }
    Ok(found)
}

/// Every commit on the permanent history, which is what "in the history" has to mean for this to be reproducible.
///
/// `origin/main` rather than `--all`, because `--all` answers differently in each place it runs: a workstation
/// keeps remote-tracking refs for branches the remote deleted long ago, so it resolves hashes a fresh clone
/// cannot, and the check then passes locally and fails on CI. `origin/main` is the one ref every checkout agrees
/// on. It is also the honest bar: a hash that is only reachable from the branch in flight stops resolving the
/// moment that branch squash-merges, so accepting it now would just defer the failure.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the scan; kept separate for readability"
)]
/// `None` where the ref is absent, which is a checkout this check cannot speak about rather than a failure.
/// The docker image builds copy the tree in and run the battery inside the container, where there is no remote
/// and so no `origin/main`; a hard error there would fail a lane over the shape of its checkout instead of over
/// anything in the repo.
fn permanent_commits() -> Result<Option<HashSet<String>>, Error> {
    if Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "origin/main"])
        .output_checked()
        .is_err()
    {
        return Ok(None);
    }
    let listing = Command::new("git").args(["rev-list", "origin/main"]).output_checked()?;
    let text = String::from_utf8(listing.stdout)?;
    Ok(Some(text.lines().map(str::to_owned).collect()))
}

/// The `owner/repo` this checkout pushes to, which says which commit URLs are this repository's.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the report; kept separate for readability"
)]
fn origin_slug() -> Option<String> {
    let remote = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .output_checked()
        .ok()?;
    let url = String::from_utf8(remote.stdout).ok()?;
    let trimmed = url.trim().trim_end_matches(".git");
    let tail = trimmed
        .rsplit_once("github.com")
        .map(|(_, rest)| rest.trim_start_matches([':', '/']))?;
    Some(tail.to_owned())
}

/// Reports every unreachable hash and returns how many there were.
#[expect(
    clippy::print_stdout,
    clippy::single_call_fn,
    reason = "one check of the repo-check CLI, called once by main; its findings on stdout are the tool's output"
)]
pub(crate) fn run(files: &[String]) -> Result<usize, Error> {
    // With no GitHub `origin` the placeholder matches no real URL, so every commit URL is left alone as foreign.
    let slug = origin_slug().unwrap_or_else(|| "<owner>/<repo>".to_owned());
    let repo_url = format!("{GITHUB}{slug}");
    let job = Regex::new(&format!(
        r"(?i-u){}/actions/runs/\d+/job/\d+\b",
        regex::escape(&repo_url),
    ))?;
    let own_url = format!("{repo_url}{URL_MARKER}").to_ascii_lowercase();
    let hashes = collect(files, &own_url, &job)?;
    let Some(known) = permanent_commits()? else {
        println!("repo-check commit-hashes: no origin/main to judge against in this checkout; skipping");
        return Ok(0);
    };
    let missing: Vec<&String> = hashes.keys().filter(|hash| !known.contains(*hash)).collect();
    if missing.is_empty() {
        println!("repo-check commit-hashes: {} hashes, all reachable", hashes.len());
        return Ok(0);
    }
    // The report below runs only on a tree with a finding, which the tree CI measures coverage on never has.
    for hash in &missing {
        for site in hashes.get(*hash).map_or_default(Vec::as_slice) {
            println!("{}:{}: commit {hash} is not on origin/main", site.path, site.line);
        }
    }
    println!("{REMEDY_START}{slug}{REMEDY_END}");
    println!(
        "repo-check commit-hashes: {} of {} hashes are unreachable",
        missing.len(),
        hashes.len(),
    );
    Ok(missing.len())
}
