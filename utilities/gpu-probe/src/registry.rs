//! The registry a submission is added to: `libs/gpu-probe/signatures`, or a directory of the same shape.
//!
//! The directory holds `header.yaml`, the header; `curated/`, one file of entries per interface, named for it; and
//! `submitted/`, plain-text files of submissions proposed from the hosted probe page, waiting to be filed under
//! `curated/`.
//!
//! A submission is one signature, or one interface a browser withheld, and the one place it was seen. When the file
//! of its interface already holds that signature, the place is added to the entry's `seen` rows, unless an identical
//! row is there already; otherwise the submission becomes a new entry at the end of the file, which is made if the
//! interface has none yet. The file is edited as text, a row inserted or an entry appended in the layout the file
//! already has, so its comments and every other entry stay byte for byte as they were.
#![expect(
    clippy::single_call_fn,
    reason = "each step of Registry::register is a named function for readability; most are called from one place"
)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use et_gpu_probe::{CANVAS_BROWSERLEAKS, CANVAS_BROWSERLEAKS_RESULTS, RowError, Sighting, Signature};
use serde::Deserialize;
use serde_json::Value;

/// The most results one signature may hold.
const MAX_RESULTS: usize = 256;

/// The longest a name may be: an interface's, or a result's.
const MAX_NAME: usize = 64;

/// The longest a result's value may be.
const MAX_VALUE: usize = 128;

/// The longest free text may be: a label, a reason, or a row's free-text field.
const MAX_TEXT: usize = 200;

/// The widest a line of the registry's files may be.
const LINE_WIDTH: usize = 120;

/// What a line carrying on an entry's label or reason starts with: deeper than the entry's fields.
const CONTINUED: &str = "      ";

/// What a line carrying on a field of a `seen` row starts with: deeper than the row's fields.
const ROW_CONTINUED: &str = "          ";

/// The line each entry of the registry starts with, before the interface it was measured through.
const ENTRY_START: &str = "  - interface:";

/// The line a file of entries starts with, before its first entry.
const ENTRIES_START: &str = "signatures:\n";

/// The registry's header, in its directory: what a row may say, and the probe set the signatures answer.
const HEADER: &str = "header.yaml";

/// The directory of the registry's entries, one file per interface.
const CURATED: &str = "curated";

/// The directory of submissions proposed from the hosted probe page, waiting to be filed under [`CURATED`].
const SUBMITTED: &str = "submitted";

/// The extension of each file of entries under [`CURATED`].
const ENTRIES_EXTENSION: &str = "yaml";

/// The extension of each file of submissions under [`SUBMITTED`].
const SUBMITTED_EXTENSION: &str = "txt";

/// The directory of the lock file and staged copy of each file of entries.
///
/// They are kept apart so that [`CURATED`] holds the entries alone.
const WRITING: &str = "writing";

/// The repository's own registry directory, from the repository's root.
const REPOSITORY_REGISTRY: &str = "libs/gpu-probe/signatures";

/// Every field a row may carry, in the order the registry writes them.
pub(crate) const ROW_ORDER: [&str; 20] = [
    "browser",
    "browser_version",
    "os",
    "os_version",
    "cpu_arch",
    "cpu_version",
    "gpu",
    "gpu_version",
    "driver",
    "driver_version",
    "api_version",
    "backend",
    "device",
    "runtime",
    "environment",
    "defence",
    "reported",
    "window",
    "date",
    "source",
];

/// The field of a row holding the browser's version, which a sighting is matched by its major version alone.
///
/// It names one release, or a range of them as the first and last joined by [`RANGE`]: `157.0.8103.78 to
/// 158.0.8127.36`. A range is what a row becomes when another release of the browser gives the same answers on the same
/// machine, and it takes in every major version from its first to its last.
const BROWSER_VERSION: &str = "browser_version";

/// What joins the first and last release of a range of browser versions.
const RANGE: &str = " to ";

/// What an embedding browser's version names the Chromium it is built on after.
///
/// `Claude 6.28899.6 (Chromium 156.0.8078.100)` is one: the release its answers are Chromium's of is that Chromium's.
const CHROMIUM: &str = "Chromium ";

/// The fields of a row saying when and by which run it was first seen, which no sighting is matched by.
///
/// A rerun on a later day, or another CI run, is the sighting already on record, and the row keeps its first day and
/// run.
const FIRST_SEEN: [&str; 2] = ["date", "source"];

/// The field of a row naming the driver settings in force when it was seen.
const ENVIRONMENT: &str = "environment";

/// The fields of a row whose values come from fixed sets, which the registry writes unquoted.
const ENUMERATED: [&str; 6] = ["browser", "os", "cpu_arch", "gpu", "backend", "window"];

/// What is wrong with a submission, or what stopped it being added.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RegisterError {
    /// The interface is not a name.
    #[error("interface must be a name of letters, digits, '_', '.' and '-', starting with a letter")]
    Interface,
    /// A free-text field is empty, too long, or holds a control character.
    #[error("{0} must be 1 to {MAX_TEXT} characters with no control characters")]
    Text(String),
    /// A signature's results are missing, too many, or not names beside plain values.
    #[error("results must map 1 to {MAX_RESULTS} names to values of letters, digits and '?_.+-'")]
    Results,
    /// A withheld interface carries results, or a signature a reason.
    #[error("a blocked interface takes a reason and no results, and a signature results and no reason")]
    Blocked,
    /// The row of where the submission was seen is not one the registry can read.
    #[error("seen: {0}")]
    Row(#[from] RowError),
    /// The submission records a range of browser releases taking in one another entry records answering otherwise.
    #[error("browser_version {0} takes in a release the registry records answering otherwise")]
    Contradicted(String),
    /// The registry file could not be read or written.
    #[error("the registry could not be read or written: {0}")]
    Io(#[from] std::io::Error),
    /// The registry file is not the YAML it should be.
    #[error("the registry is not valid YAML: {0}")]
    Parse(#[from] serde_saphyr::Error),
    /// The registry's text is not laid out as the YAML says it is, so there is nowhere to insert a row.
    #[error("the registry's entry {0} has no `results:` or `blocked:` line to insert a row before")]
    Layout(usize),
    /// Adding to entry `0` (a new one, if past the last) in the registry's text would not read back as that addition.
    #[error("the registry's layout around entry {0} is not one a sighting can be added to; it was left as it was")]
    Unwritable(usize),
    /// Another request panicked while it held the registry.
    #[error("the registry lock was poisoned by a failed request")]
    Poisoned,
    /// A file of entries does not open with the `signatures:` line every one starts with.
    #[error("a file of entries must start with a `signatures:` line")]
    NotEntries,
    /// An entry is filed under another interface than its own, in the file of the one named.
    #[error("an entry measured through {0} is filed under another interface")]
    Misfiled(String),
    /// A file of submissions is not laid out as the hosted probe page writes one.
    #[error("line {line}: {problem}")]
    Submitted {
        /// The line at fault, counting from 1.
        line: usize,
        /// What is wrong with it.
        problem: &'static str,
    },
}

impl RegisterError {
    /// Whether the submission itself is at fault, as against the registry it was to be added to.
    #[must_use]
    pub const fn is_rejection(&self) -> bool {
        matches!(
            self,
            Self::Interface | Self::Text(_) | Self::Results | Self::Blocked | Self::Row(_) | Self::Contradicted(_),
        )
    }
}

impl<Guard> From<std::sync::PoisonError<Guard>> for RegisterError {
    fn from(_poisoned: std::sync::PoisonError<Guard>) -> Self {
        Self::Poisoned
    }
}

/// One signature, or one interface a browser withheld, beside the one place it was seen.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Submission {
    /// The interface the signature was measured through, as the registry files it.
    pub interface: String,
    /// What the entry is, in a line.
    pub label: String,
    /// Each result's name beside its value, in the order the mechanism gives them; empty for a withheld interface.
    #[serde(default)]
    pub results: Results,
    /// Whether the interface was withheld, so that there are no results.
    #[serde(default)]
    pub blocked: bool,
    /// Why the interface was withheld; empty for a signature.
    #[serde(default)]
    pub reason: String,
    /// Where it was seen, as a row of the registry.
    pub seen: BTreeMap<String, String>,
}

impl Submission {
    /// A signature measured through `interface`, filed as `label` if it is new, with `results`, seen at `seen`.
    #[must_use]
    pub fn signature(
        interface: &str,
        label: &str,
        results: Vec<(String, String)>,
        seen: BTreeMap<String, String>,
    ) -> Self {
        Self {
            interface: interface.to_owned(),
            label: label.to_owned(),
            results: Results(results),
            blocked: false,
            reason: String::default(),
            seen,
        }
    }

    /// `interface` withheld for `reason`, filed as `label` if it is new, seen at `seen`.
    #[must_use]
    pub fn withheld(interface: &str, label: &str, reason: &str, seen: BTreeMap<String, String>) -> Self {
        Self {
            interface: interface.to_owned(),
            label: label.to_owned(),
            results: Results::default(),
            blocked: true,
            reason: reason.to_owned(),
            seen,
        }
    }

    /// What `signature` answered through `interface`, filed as `label` if it is new, seen at `seen`.
    #[must_use]
    pub fn measured(interface: &str, signature: &Signature, label: &str, seen: BTreeMap<String, String>) -> Self {
        let results = signature
            .results()
            .into_iter()
            .map(|(name, word)| (name.to_owned(), word))
            .collect();
        Self::signature(interface, label, results, seen)
    }
}

/// A registry row from its `fields`, each name beside its value.
#[must_use]
pub fn row(fields: &[(&str, &str)]) -> BTreeMap<String, String> {
    fields
        .iter()
        .map(|(field, value)| ((*field).to_owned(), (*value).to_owned()))
        .collect()
}

/// A signature's results, each name beside its value, kept in the order they were given.
///
/// The registry lists an entry's results in the order its mechanism gives them -- the probes' output order -- so a new
/// entry is written in the order the submission held them, where a sorted map would lose it.
#[derive(Debug, Default)]
pub struct Results(Vec<(String, String)>);

impl Results {
    /// Each name beside its value, in the order they were given.
    #[must_use]
    pub fn pairs(&self) -> &[(String, String)] {
        &self.0
    }

    /// The results keyed by name, which is how two signatures are compared: order does not make them different.
    fn by_name(&self) -> BTreeMap<String, String> {
        self.0.iter().cloned().collect()
    }
}

impl<'de> Deserialize<'de> for Results {
    fn deserialize<Input>(deserializer: Input) -> Result<Self, Input::Error>
    where
        Input: serde::Deserializer<'de>,
    {
        deserializer.deserialize_map(InOrder)
    }
}

/// Reads a map into [`Results`] one pair at a time, which keeps the pairs in order.
struct InOrder;

impl<'de> serde::de::Visitor<'de> for InOrder {
    type Value = Results;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a map of result names to values")
    }

    fn visit_map<Pairs>(self, mut map: Pairs) -> Result<Results, Pairs::Error>
    where
        Pairs: serde::de::MapAccess<'de>,
    {
        let mut results = Vec::new();
        while let Some(pair) = map.next_entry()? {
            results.push(pair);
        }
        Ok(Results(results))
    }
}

/// What became of a submission that was accepted.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Outcome {
    /// It became a new entry, and its interface's file now holds this many.
    Added(usize),
    /// Its row was added to the entry with this label.
    Sighted(String),
    /// The entry with this label already held the same row, so nothing changed.
    Present(String),
    /// A row of the entry with this label now takes in the submission's release, widened to the range given.
    ///
    /// The row was the same sighting in all but the browser's version.
    Widened(String, String),
    /// Another entry withholding the interface for the same reason was merged into the entry now with this label.
    Merged(String),
    /// A row the entry with this label already recorded in another of its rows was dropped.
    Deduplicated(String),
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Added(entries) => write!(f, "added as entry {entries} of its interface"),
            Self::Sighted(label) => write!(f, "added a sighting to: {label}"),
            Self::Present(label) => write!(f, "already present: {label}"),
            Self::Widened(label, versions) => {
                write!(f, "widened a sighting to browser versions {versions} of: {label}")
            }
            Self::Merged(label) => write!(f, "merged an entry withheld for the same reason into: {label}"),
            Self::Deduplicated(label) => write!(f, "dropped a row another row records from: {label}"),
        }
    }
}

/// A file of entries, as far as matching a submission needs to read it.
#[derive(Clone, Default, Deserialize, PartialEq)]
struct File {
    /// Every entry, in file order.
    #[serde(default)]
    signatures: Vec<Entry>,
}

/// One entry of the registry, as far as matching a submission needs to read it.
#[derive(Clone, Deserialize, PartialEq)]
struct Entry {
    /// The interface it was measured through.
    interface: String,
    /// What it is, in a line.
    label: String,
    /// Each result's name beside its value.
    #[serde(default)]
    results: BTreeMap<String, String>,
    /// Whether it records a withheld interface.
    #[serde(default)]
    blocked: bool,
    /// Why the interface was withheld; empty for a signature.
    #[serde(default)]
    reason: String,
    /// Every place it was seen.
    #[serde(default)]
    seen: Vec<BTreeMap<String, String>>,
}

impl Entry {
    /// Whether `submission` is a sighting of this entry: the same signature, or the same interface withheld.
    ///
    /// A withheld interface is matched by its reason, which is the answer a withheld interface gives, as its results
    /// are a signature's; its label only describes where it has been seen, and changes with what a submission names.
    fn holds(&self, submission: &Submission) -> bool {
        self.interface == submission.interface
            && self.blocked == submission.blocked
            && if submission.blocked {
                self.reason == submission.reason
            } else {
                let given = submission.results.by_name();
                self.results == given || self.drawn_alike(&given, submission)
            }
    }

    /// Whether `given`, the results of `submission`, are this entry's drawing encoded otherwise.
    ///
    /// A canvas read as a PNG records the PNG's hash and the hash of its pixels. A browser can encode the same pixels
    /// as other PNG bytes from one session to the next, so results that differ only in that encoding, giving the same
    /// pixels, are one answer -- where this entry records that browser already, since another browser's encoding
    /// differing is an answer of its own. An entry recorded before the pixels were is matched by its encoding alone.
    /// Only that interface's results are a PNG and its pixels, so no other interface's are taken as alike.
    fn drawn_alike(&self, given: &BTreeMap<String, String>, submission: &Submission) -> bool {
        let [encoding, pixels] = CANVAS_BROWSERLEAKS_RESULTS;
        if self.interface != CANVAS_BROWSERLEAKS {
            return false;
        }
        let without = |results: &BTreeMap<String, String>, left_out: &str| -> BTreeMap<String, String> {
            results
                .iter()
                .filter(|(name, _)| name.as_str() != left_out)
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        };
        if !given.contains_key(pixels) {
            return false;
        }
        if !self.results.contains_key(pixels) {
            return self.results == without(given, pixels);
        }
        let browser = submission.seen.get("browser");
        without(&self.results, encoding) == without(given, encoding)
            && self.seen.iter().any(|row| row.get("browser") == browser)
    }

    /// Whether `other` withholds the same interface for the same reason, so the two are one answer recorded twice.
    fn withheld_alike(&self, other: &Self) -> bool {
        self.blocked && other.blocked && self.interface == other.interface && self.reason == other.reason
    }
}

/// One file of a registry's entries, which one request at a time adds to.
#[derive(Debug)]
pub struct Registry {
    /// The file.
    path: PathBuf,
    /// The lock file every writer of the file locks, in or out of this process.
    lock_file: PathBuf,
    /// Where each update is written before it is renamed over the file.
    staged: PathBuf,
    /// Held for the whole of each read, change and write, so that two submissions never interleave.
    lock: Mutex<()>,
}

impl Registry {
    /// The entries held in the file at `path`, which need not exist yet.
    ///
    /// Its lock file and staged copy are written beside it.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        let working = path.clone();
        Self::working_at(path, &working)
    }

    /// The entries held in the file at `path`, which need not exist yet, with its lock file and staged copy elsewhere.
    ///
    /// They are written at `working` with the extensions `yaml.lock` and `yaml.partial`. The staged copy is renamed
    /// over the file, so `working` must be on the same file system.
    #[must_use]
    pub fn working_at(path: PathBuf, working: &Path) -> Self {
        Self {
            path,
            lock_file: working.with_extension("yaml.lock"),
            staged: working.with_extension("yaml.partial"),
            lock: Mutex::new(()),
        }
    }

    /// The file the registry is held in.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Add `submission` to the registry, once it is valid.
    ///
    /// The whole read, change and write is held against every other writer: another request through this `Registry`,
    /// and another process -- a `gpu-probe` run beside a running server -- through a lock file beside the registry,
    /// which is left in place for the next writer to lock. An update that would not read back as the registry with just
    /// this one sighting added is refused, and the registry left as it was.
    ///
    /// Where more than one entry holds the submission, as an encoding of the same drawing can, one already recording
    /// the sighting is taken before the first of them. A range another entry through the interface records across the
    /// submission's release, and alike it but for the version, is then split into a row for each of its two ends: the
    /// measured release answering otherwise outweighs the range's claim about it, and the two rows are what filing the
    /// sightings in the other order leaves, so one release has one answer whichever is filed first. A submission
    /// recording a range itself is refused where another entry records a release in it answering otherwise, as no split
    /// leaves that release one answer when the range's own ends lie on either side of it.
    pub fn register(&self, submission: &Submission) -> Result<Outcome, RegisterError> {
        let others = validate(submission)?;
        let _held = self.lock.lock()?;
        let _lock_file = self.lock_file()?;
        let (text, file) = self.read()?;
        let row = row_text(&submission.seen, &others);
        let holding: Vec<(usize, &Entry)> = file
            .signatures
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.holds(submission))
            .collect();
        if let Some((_, entry)) = holding
            .iter()
            .find(|(_, entry)| entry.seen.iter().any(|row| covers(row, &submission.seen)))
        {
            return Ok(Outcome::Present(entry.label.clone()));
        }
        let filed_under = holding.first().map_or(file.signatures.len(), |(index, _)| *index);
        if let Some(given) = submission.seen.get(BROWSER_VERSION)
            && given.contains(RANGE)
            && contradicted(
                &file.signatures,
                filed_under,
                &submission.interface,
                &submission.seen,
                given,
            )
        {
            return Err(RegisterError::Contradicted(given.clone()));
        }
        let (updated, outcome, index) = if let Some((index, _)) = holding.first() {
            let (updated, outcome) = sighting(&text, &file, *index, &submission.seen, &row)?;
            (updated, outcome, *index)
        } else {
            let added = Outcome::Added(file.signatures.len().saturating_add(1));
            let updated = append_entry(&text, submission, &row);
            reads_back(&updated, &file, file.signatures.len())?;
            (updated, added, file.signatures.len())
        };
        let updated = split_ranges(updated, index, &submission.interface, &submission.seen)?;
        self.replace(updated)?;
        Ok(outcome)
    }

    /// Record each answer once in the file, and each place it was seen once.
    ///
    /// Three changes are made, each under the same lock as [`Self::register`] and checked to read back as just that
    /// change, until none is left to make:
    ///
    /// - Entries withholding the same interface for the same reason are merged into the first, which takes the others'
    ///   rows and a label naming every browser and system its rows record.
    /// - A row another row of its entry records, as [`Self::register`] would find it already present, is dropped.
    /// - Two rows of an entry that differ only in the browser's release are merged into one with a range, as
    ///   [`Self::register`] widens a row for a sighting, with the same checks: the two versions written the same way,
    ///   and no other entry recording a release inside the range answering otherwise. The row first in the entry is
    ///   kept, with its first day and run.
    ///
    /// What each change made is given in the order made; one whose text cannot be rewritten is left as it was.
    pub fn compact(&self) -> Result<Vec<Outcome>, RegisterError> {
        let _held = self.lock.lock()?;
        let _lock_file = self.lock_file()?;
        let (mut text, mut file) = self.read()?;
        let mut outcomes = Vec::new();
        // Each change removes an entry or a row, and the changes are found again from the text it leaves, so the loop
        // ends.
        'merging: loop {
            for change in changes(&file) {
                if let Ok((updated, after, outcome)) = change.apply(&text, &file) {
                    outcomes.push(outcome);
                    text = updated;
                    file = after;
                    continue 'merging;
                }
            }
            break;
        }
        if !outcomes.is_empty() {
            self.replace(text)?;
        }
        Ok(outcomes)
    }

    /// The lock file every writer of the file locks, locked, which holds it until it is dropped.
    fn lock_file(&self) -> Result<fs_err::File, RegisterError> {
        let lock_file = fs_err::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&self.lock_file)?;
        lock_file.file().lock()?;
        Ok(lock_file)
    }

    /// The file's text and what it reads as: a file with no entries where there is no file yet.
    fn read(&self) -> Result<(String, File), RegisterError> {
        match fs_err::read_to_string(&self.path) {
            Ok(text) => {
                let file: File = serde_saphyr::from_str(&text)?;
                Ok((text, file))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok((ENTRIES_START.to_owned(), File::default()))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Write `updated` as the file.
    ///
    /// It is written beside the registry and renamed over it, so the registry is never seen half written. A staged file
    /// the rename did not take is removed; that removal is best effort, as a write that failed may have left nothing
    /// to remove.
    fn replace(&self, updated: String) -> Result<(), RegisterError> {
        let replaced = fs_err::write(&self.staged, updated).and_then(|()| fs_err::rename(&self.staged, &self.path));
        if replaced.is_err() {
            let _removed: Result<(), std::io::Error> = fs_err::remove_file(&self.staged);
        }
        replaced?;
        Ok(())
    }
}

/// What is wrong with one file of a registry directory, or what stopped it being read or filed.
#[derive(Debug, thiserror::Error)]
#[error("{}: {problem}", path.display())]
#[non_exhaustive]
pub struct FileError {
    /// The file.
    pub path: PathBuf,
    /// What is wrong with it, boxed so an error is as small as a path and a pointer.
    pub problem: Box<RegisterError>,
}

impl FileError {
    /// A `problem` with the file at `path`.
    fn new<Problem>(path: &Path, problem: Problem) -> Self
    where
        Problem: Into<RegisterError>,
    {
        Self {
            path: path.to_owned(),
            problem: Box::new(problem.into()),
        }
    }
}

/// `result`, any problem it holds named as one with the file at `path`.
fn in_file<Value, Problem>(path: &Path, result: Result<Value, Problem>) -> Result<Value, FileError>
where
    Problem: Into<RegisterError>,
{
    match result {
        Ok(value) => Ok(value),
        Err(problem) => Err(FileError::new(path, problem)),
    }
}

/// A registry directory: its header, a file of entries per interface, and the submissions waiting to be filed.
#[derive(Debug)]
pub struct RegistryTree {
    /// The directory.
    dir: PathBuf,
}

impl RegistryTree {
    /// The registry held in the directory `dir`.
    #[must_use]
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The repository's own registry, found from the working directory.
    #[must_use]
    pub fn repository() -> Self {
        Self::new(edge_toolkit::config::get_project_root().join(REPOSITORY_REGISTRY))
    }

    /// Add `submission` to the file of its interface's entries, as [`Registry::register`] does.
    pub fn register(&self, submission: &Submission) -> Result<Outcome, RegisterError> {
        // The interface is checked to be a name before it is made into a path, so it cannot name a file elsewhere.
        let _others: Vec<&str> = validate(submission)?;
        self.entries(&format!("{}.yaml", submission.interface))?
            .register(submission)
    }

    /// Merge the rows of every file of entries that differ only in the browser's release.
    ///
    /// Each file is compacted as [`Registry::compact`] does, and what became of each that changed is given beside it.
    pub fn compact(&self) -> Result<Vec<(PathBuf, Vec<Outcome>)>, FileError> {
        let mut compacted = Vec::new();
        for path in self.files(CURATED, ENTRIES_EXTENSION)? {
            let name = path.file_name().and_then(std::ffi::OsStr::to_str).unwrap_or_default();
            let outcomes = in_file(&path, self.entries(name).and_then(|entries| entries.compact()))?;
            if !outcomes.is_empty() {
                compacted.push((path, outcomes));
            }
        }
        Ok(compacted)
    }

    /// The file of entries named `file`, which writes its lock file and staged copy in the working directory.
    ///
    /// Only the working directory is made, so a registry directory that does not exist is an error, not created.
    fn entries(&self, file: &str) -> Result<Registry, RegisterError> {
        let writing = self.dir.join(WRITING);
        match fs_err::create_dir(&writing) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error.into()),
            Ok(()) | Err(_) => {}
        }
        Ok(Registry::working_at(
            self.dir.join(CURATED).join(file),
            &writing.join(file),
        ))
    }

    /// The registry as one YAML document: the header, then every entry, their files taken in name order.
    pub fn text(&self) -> Result<String, FileError> {
        let header = self.dir.join(HEADER);
        let mut text = read(&header)?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(ENTRIES_START);
        for path in self.files(CURATED, ENTRIES_EXTENSION)? {
            let entries = read(&path)?;
            let body = in_file(
                &path,
                entries.strip_prefix(ENTRIES_START).ok_or(RegisterError::NotEntries),
            )?;
            text.push_str(body);
        }
        Ok(text)
    }

    /// Check every file but the header, answering how many submissions are waiting to be filed.
    ///
    /// Each entry must be filed under its own interface, and each waiting submission must be one the registry would
    /// take. That is what keeps a submission proposed from the hosted page from being merged unless it can be filed.
    pub fn check(&self) -> Result<usize, FileError> {
        for path in self.files(CURATED, ENTRIES_EXTENSION)? {
            let file: File = parse(&path)?;
            let own = path.file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or_default();
            if let Some(stray) = file.signatures.iter().find(|entry| entry.interface != own) {
                return Err(FileError::new(&path, RegisterError::Misfiled(stray.interface.clone())));
            }
        }
        let mut waiting = 0_usize;
        for path in self.files(SUBMITTED, SUBMITTED_EXTENSION)? {
            let submissions = waiting_in(&path)?;
            for submission in &submissions {
                let _others: Vec<&str> = in_file(&path, validate(submission))?;
            }
            waiting = waiting.saturating_add(submissions.len());
        }
        Ok(waiting)
    }

    /// File every waiting submission with [`Self::register`], removing each submitted file once all of it is filed.
    ///
    /// What became of each submission is given beside the file it came from. A submission refused stops the filing,
    /// and its file stays where it was; those before it in the file are filed already, and are found present when it
    /// is filed again. Every file of entries is then compacted with [`Self::compact`], and each merge given beside the
    /// file it was made in.
    pub fn fold(&self) -> Result<Vec<(PathBuf, Vec<Outcome>)>, FileError> {
        let mut folded = Vec::new();
        for path in self.files(SUBMITTED, SUBMITTED_EXTENSION)? {
            let filed: Result<Vec<_>, _> = waiting_in(&path)?
                .iter()
                .map(|submission| self.register(submission))
                .collect();
            let outcomes = in_file(&path, filed)?;
            in_file(&path, fs_err::remove_file(&path))?;
            folded.push((path, outcomes));
        }
        folded.extend(self.compact()?);
        Ok(folded)
    }

    /// Every file named `*.<extension>` in the directory `part` of the registry, in name order.
    ///
    /// There are none if there is no such directory.
    fn files(&self, part: &str, extension: &str) -> Result<Vec<PathBuf>, FileError> {
        let dir = self.dir.join(part);
        let listed = match fs_err::read_dir(&dir) {
            Ok(listed) => listed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(FileError::new(&dir, error)),
        };
        let mut files = Vec::new();
        for item in listed {
            let path = in_file(&dir, item)?.path();
            if path.extension().is_some_and(|named| named == extension) {
                files.push(path);
            }
        }
        files.sort();
        Ok(files)
    }
}

/// The text of the file at `path`.
fn read(path: &Path) -> Result<String, FileError> {
    in_file(path, fs_err::read_to_string(path))
}

/// Every submission the file of submissions at `path` holds.
fn waiting_in(path: &Path) -> Result<Vec<Submission>, FileError> {
    in_file(path, crate::submitted::parse(&read(path)?))
}

/// The file at `path`, read as YAML.
fn parse<Read>(path: &Path) -> Result<Read, FileError>
where
    Read: serde::de::DeserializeOwned,
{
    in_file(path, serde_saphyr::from_str(&read(path)?))
}

/// Check `updated` reads back as `before` with only the one row added.
///
/// That row is in entry `index`, a new last entry if past the end, and every other entry reads back as it was.
///
/// The update is made by editing text, which assumes the layout this server writes. A registry edited by hand into
/// another one -- an empty `signatures: []` or `seen: []` list, say -- would otherwise be written over with YAML that
/// no longer parses, or parses as something else.
fn reads_back(updated: &str, before: &File, index: usize) -> Result<(), RegisterError> {
    let rows = |file: &File| file.signatures.get(index).map_or(0, |entry| entry.seen.len());
    let entries = before
        .signatures
        .len()
        .saturating_add(usize::from(index == before.signatures.len()));
    let Ok(after) = serde_saphyr::from_str::<File>(updated) else {
        return Err(RegisterError::Unwritable(index));
    };
    // Every other entry must read back as it did: one whose `seen` list is a YAML alias of the one written to would
    // otherwise gain the row too, a sighting of a signature nobody submitted.
    let others_unchanged = after
        .signatures
        .iter()
        .zip(&before.signatures)
        .enumerate()
        .all(|(position, (now, was))| position == index || now == was);
    if after.signatures.len() == entries && rows(&after) == rows(before).saturating_add(1) && others_unchanged {
        return Ok(());
    }
    Err(RegisterError::Unwritable(index))
}

/// Whether `row`, already in the registry, records `seen`: it gives every field `seen` gives, with the same value.
///
/// A row written by hand often carries more than a submission can know -- the machine's name, the OS release -- and
/// a submission that tells it nothing new is a sighting already on record, not one to add beside it. Only the entry
/// holding the same signature is asked, so a browser's version is compared by its major version alone, and a row
/// recording a range of them takes in every one from its first to its last: a point release that answers the same is
/// the sighting already on record, and one that answers differently is another entry.
///
/// The driver settings are the exception to a held row knowing more: a driver run with no setting is not one run with
/// `INTEL_DEBUG=nofc`, so both rows must give the same `environment`, or neither give one.
fn covers(row: &BTreeMap<String, String>, seen: &BTreeMap<String, String>) -> bool {
    row.get(ENVIRONMENT) == seen.get(ENVIRONMENT)
        && seen
            .iter()
            .filter(|(field, _)| !FIRST_SEEN.contains(&field.as_str()))
            .all(|(field, value)| {
                row.get(field).is_some_and(|held| {
                    if field == BROWSER_VERSION {
                        takes_in(held, value)
                    } else {
                        held == value
                    }
                })
            })
}

/// The first and last release `version` names: the two ends of a range, or the one release twice.
fn ends(version: &str) -> [&str; 2] {
    version.split_once(RANGE).map_or([version, version], <[&str; 2]>::from)
}

/// The numbers of one release's version, in order, which releases of one browser sort by.
///
/// They are those of the Chromium an embedding browser names, or else every number in the version.
fn release(version: &str) -> Vec<u64> {
    let numbered = version
        .split_once(CHROMIUM)
        .map_or(version, |(_embedder, chromium)| chromium);
    numbered
        .split(|character: char| !character.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .map(|run| run.parse().unwrap_or(u64::MAX))
        .collect()
}

/// The major versions of the first and last release `version` names, or fewer where an end names no number.
fn majors(version: &str) -> Vec<u64> {
    ends(version)
        .iter()
        .filter_map(|end| release(end).first().copied())
        .collect()
}

/// Whether every major version `given` names is one `held` takes in; a version naming no number takes in only itself.
fn takes_in(held: &str, given: &str) -> bool {
    match (majors(held).as_slice(), majors(given).as_slice()) {
        ([low, high], [start, end]) => low <= start && end <= high,
        _ => held == given,
    }
}

/// Whether `one` and `other` name any major version in common; a version naming no number shares only with itself.
fn overlaps(one: &str, other: &str) -> bool {
    match (majors(one).as_slice(), majors(other).as_slice()) {
        ([low, high], [start, end]) => low <= end && start <= high,
        _ => one == other,
    }
}

/// The text before the first digit of `version`, which two versions of one browser written the same way share.
fn spelling(version: &str) -> &str {
    version
        .split(|character: char| character.is_ascii_digit())
        .next()
        .unwrap_or_default()
}

/// Whether `held` and `seen` are the same sighting in all but the browser's version and when it was first seen.
fn same_but_version(held: &BTreeMap<String, String>, seen: &BTreeMap<String, String>) -> bool {
    let rest = |row: &BTreeMap<String, String>| -> BTreeMap<String, String> {
        row.iter()
            .filter(|(field, _)| *field != BROWSER_VERSION && !FIRST_SEEN.contains(&field.as_str()))
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect()
    };
    rest(held) == rest(seen)
}

/// Whether the row `held` can be widened to take in the release `seen` was measured in.
///
/// It can where the two are the same sighting but for the browser's version, and both versions are numbered and written
/// the same way, so a range from one to the other reads as one; else `seen` is a row of its own.
fn widens(held: &BTreeMap<String, String>, seen: &BTreeMap<String, String>) -> bool {
    let (Some(held_version), Some(given)) = (held.get(BROWSER_VERSION), seen.get(BROWSER_VERSION)) else {
        return false;
    };
    let numbered = majors(held_version).len() == 2 && majors(given).len() == 2;
    let spelled = ends(held_version)
        .iter()
        .chain(&ends(given))
        .all(|end| spelling(end) == spelling(given));
    numbered && spelled && same_but_version(held, seen)
}

/// The range a row recording `held` records once it also takes in `given`: from the earliest of them to the latest.
///
/// Either may be one release or a range of them.
fn widened(held: &str, given: &str) -> String {
    let releases: Vec<&str> = ends(held).into_iter().chain(ends(given)).collect();
    let earliest = releases.iter().min_by_key(|end| release(end)).unwrap_or(&given);
    let latest = releases.iter().max_by_key(|end| release(end)).unwrap_or(&given);
    [*earliest, RANGE, *latest].concat()
}

/// Two rows of one entry that can be merged into one recording a range of browser releases.
struct Merge {
    /// The entry, by its place in the file.
    index: usize,
    /// The row kept, which records the range, by its place in the entry.
    kept: usize,
    /// The row removed, later in the entry than the one kept.
    dropped: usize,
    /// The range the kept row records.
    versions: String,
}

/// Every pair of rows in `file` that [`Registry::compact`] may merge, entry by entry, the earliest rows first.
///
/// A pair may be merged where the later row is one the earlier could be widened to take in, as a sighting would widen
/// it, and no other entry records a release inside the range they make answering otherwise.
fn merges(file: &File) -> Vec<Merge> {
    let mut found = Vec::new();
    for (index, entry) in file.signatures.iter().enumerate() {
        for (kept, held) in entry.seen.iter().enumerate() {
            for (dropped, seen) in entry.seen.iter().enumerate().skip(kept.saturating_add(1)) {
                if !widens(held, seen) {
                    continue;
                }
                let version = |row: &BTreeMap<String, String>| row.get(BROWSER_VERSION).cloned().unwrap_or_default();
                let versions = widened(&version(held), &version(seen));
                if !contradicted(&file.signatures, index, &entry.interface, seen, &versions) {
                    found.push(Merge {
                        index,
                        kept,
                        dropped,
                        versions,
                    });
                }
            }
        }
    }
    found
}

/// One change [`Registry::compact`] makes to a file of entries.
enum Change {
    /// Entry `from` is merged into entry `into`, earlier in the file, which takes its rows and is labelled `label`.
    Entries {
        /// The entry kept, by its place in the file.
        into: usize,
        /// The entry merged into it and removed.
        from: usize,
        /// The label the kept entry takes.
        label: String,
    },
    /// Row `dropped` of entry `index` is removed, as another of its rows records it.
    Duplicate {
        /// The entry, by its place in the file.
        index: usize,
        /// The row removed, by its place in the entry.
        dropped: usize,
    },
    /// Two rows are merged into one recording a range of browser releases.
    Range(Merge),
}

impl Change {
    /// `text`, the file `file` reads as, with this change made; what it then reads as; and what the change was.
    fn apply(&self, text: &str, file: &File) -> Result<(String, File, Outcome), RegisterError> {
        let label = |index: usize| file.signatures.get(index).map_or_default(|entry| entry.label.clone());
        match self {
            Self::Entries {
                into,
                from,
                label: merged,
            } => {
                let (updated, after) = merge_entries(text, file, *into, *from, merged)?;
                Ok((updated, after, Outcome::Merged(merged.clone())))
            }
            Self::Duplicate { index, dropped } => {
                let (updated, after) = drop_row(text, file, *index, *dropped)?;
                Ok((updated, after, Outcome::Deduplicated(label(*index))))
            }
            Self::Range(merge) => {
                let (updated, after) = merge_rows(text, file, merge)?;
                Ok((
                    updated,
                    after,
                    Outcome::Widened(label(merge.index), merge.versions.clone()),
                ))
            }
        }
    }
}

/// Every change [`Registry::compact`] may make to `file`, in the order it tries them.
///
/// Entries withheld alike come first, so their rows are then deduplicated and widened as one entry's.
fn changes(file: &File) -> Vec<Change> {
    let mut found = Vec::new();
    for (into, kept) in file.signatures.iter().enumerate() {
        for (from, other) in file.signatures.iter().enumerate().skip(into.saturating_add(1)) {
            if kept.withheld_alike(other) {
                let rows: Vec<&BTreeMap<String, String>> = kept.seen.iter().chain(&other.seen).collect();
                let label = withheld_label(&kept.interface, &rows);
                found.push(Change::Entries { into, from, label });
            }
        }
    }
    for (index, entry) in file.signatures.iter().enumerate() {
        for (dropped, row) in entry.seen.iter().enumerate() {
            let recorded =
                entry.seen.iter().enumerate().any(|(other, held)| {
                    other != dropped && covers(held, row) && (!covers(row, held) || other < dropped)
                });
            if recorded {
                found.push(Change::Duplicate { index, dropped });
            }
        }
    }
    found.extend(merges(file).into_iter().map(Change::Range));
    found
}

/// The label of an entry withholding `interface` that `rows` record: every browser and system they name.
fn withheld_label(interface: &str, rows: &[&BTreeMap<String, String>]) -> String {
    let named = |field: &str| -> Vec<String> {
        let names: std::collections::BTreeSet<&str> = rows
            .iter()
            .filter_map(|row| row.get(field).map(String::as_str))
            .collect();
        names.into_iter().map(str::to_owned).collect()
    };
    let browsers = listed(&named("browser"));
    let systems = listed(&named("os"));
    format!("{interface} withheld by {browsers} on {systems}")
}

/// `names` as a sentence lists them: `a`, `a and b`, `a, b and c`.
fn listed(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::default(),
    }
}

/// Each line of entry `index` in `text`, beside the offset it starts at: its `- interface:` line to the next entry's.
fn entry_lines(text: &str, index: usize) -> Result<Vec<(usize, &str)>, RegisterError> {
    let mut offset = 0_usize;
    let mut entries = 0_usize;
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.starts_with(ENTRY_START) {
            entries = entries.saturating_add(1);
        }
        if entries == index.saturating_add(1) {
            lines.push((offset, line));
        }
        offset = offset.saturating_add(line.len());
    }
    if lines.is_empty() {
        return Err(RegisterError::Layout(index));
    }
    Ok(lines)
}

/// The offset `lines` start at, and the one past their end.
fn span_of(lines: &[(usize, &str)]) -> (usize, usize) {
    let start = lines.first().map_or(0, |(offset, _)| *offset);
    let end = lines
        .last()
        .map_or(start, |(offset, line)| offset.saturating_add(line.len()));
    (start, end)
}

/// `text` with the bytes from `start` to `end` replaced by `with`.
fn spliced(text: &str, start: usize, end: usize, with: &str) -> String {
    let (before, rest) = text.split_at(start.min(text.len()));
    let after = rest.get(end.saturating_sub(start)..).unwrap_or_default();
    [before, with, after].concat()
}

/// `text` with entry `from` merged into entry `into`, labelled `label`, and what the file `file` then reads as.
///
/// The merged entry's rows are moved, as written, to the end of the kept one's, and the merged entry removed.
fn merge_entries(
    text: &str,
    file: &File,
    into: usize,
    from: usize,
    label: &str,
) -> Result<(String, File), RegisterError> {
    let lines = entry_lines(text, from)?;
    let rows: String = lines
        .iter()
        .skip_while(|(_, line)| !line.starts_with("      - "))
        .take_while(|(_, line)| !line.starts_with("    results:") && !line.starts_with("    blocked:"))
        .map(|(_, line)| *line)
        .collect();
    // A comment closing the entry's lines is written above the next entry, so it stays with that one.
    let ending = lines
        .iter()
        .rev()
        .take_while(|(_, line)| line.trim_start().starts_with('#'))
        .count();
    let (start, end) = span_of(lines.get(..lines.len().saturating_sub(ending)).unwrap_or_default());
    let removed = spliced(text, start, end, "");
    let updated = rewrite_label(&insert_row(&removed, into, &rows)?, into, label)?;
    let mut expected = file.clone();
    if from >= expected.signatures.len() {
        return Err(RegisterError::Unwritable(from));
    }
    let merged = expected.signatures.remove(from);
    let kept = expected
        .signatures
        .get_mut(into)
        .ok_or(RegisterError::Unwritable(into))?;
    kept.seen.extend(merged.seen);
    label.clone_into(&mut kept.label);
    reads_back_as(&updated, &expected, into)?;
    Ok((updated, expected))
}

/// `text` with the label of entry `index` written as `label`.
fn rewrite_label(text: &str, index: usize, label: &str) -> Result<String, RegisterError> {
    let lines = entry_lines(text, index)?;
    let first = lines
        .iter()
        .position(|(_, line)| line.starts_with("    label:"))
        .ok_or(RegisterError::Layout(index))?;
    let carried = lines
        .iter()
        .skip(first.saturating_add(1))
        .take_while(|(_, line)| line.starts_with(CONTINUED) && !line.starts_with("      - "))
        .count();
    let (start, end) = span_of(lines.get(first..=first.saturating_add(carried)).unwrap_or_default());
    Ok(spliced(
        text,
        start,
        end,
        &folded("    label: ", &quoted(label), CONTINUED),
    ))
}

/// `text`, the file `file` reads as, with row `dropped` of entry `index` removed, and what it then reads as.
fn drop_row(text: &str, file: &File, index: usize, dropped: usize) -> Result<(String, File), RegisterError> {
    let (start, end) = row_span(text, index, dropped)?;
    let updated = spliced(text, start, end, "");
    let mut expected = file.clone();
    let entry = expected
        .signatures
        .get_mut(index)
        .ok_or(RegisterError::Unwritable(index))?;
    if dropped >= entry.seen.len() {
        return Err(RegisterError::Unwritable(index));
    }
    let _dropped: BTreeMap<String, String> = entry.seen.remove(dropped);
    reads_back_as(&updated, &expected, index)?;
    Ok((updated, expected))
}

/// `text`, the file `file` reads as, with the rows `merge` names made one, and what it then reads as.
///
/// The later row is removed and the earlier one's browser version written as the range. It is refused where either
/// row's text is not laid out as this server writes one, or the update would not read back as just that change.
fn merge_rows(text: &str, file: &File, merge: &Merge) -> Result<(String, File), RegisterError> {
    let (start, end) = row_span(text, merge.index, merge.dropped)?;
    let (before, rest) = text.split_at(start);
    let after = rest.get(end.saturating_sub(start)..).unwrap_or_default();
    let removed = [before, after].concat();
    let updated = rewrite_version(&removed, merge.index, merge.kept, &merge.versions)?;
    let mut expected = file.clone();
    let entry = expected
        .signatures
        .get_mut(merge.index)
        .ok_or(RegisterError::Unwritable(merge.index))?;
    if merge.dropped >= entry.seen.len() {
        return Err(RegisterError::Unwritable(merge.index));
    }
    let _dropped: BTreeMap<String, String> = entry.seen.remove(merge.dropped);
    let row = entry
        .seen
        .get_mut(merge.kept)
        .ok_or(RegisterError::Unwritable(merge.index))?;
    let _was: Option<String> = row.insert(BROWSER_VERSION.to_owned(), merge.versions.clone());
    reads_back_as(&updated, &expected, merge.index)?;
    Ok((updated, expected))
}

/// Where row `position` of entry `index` is in `text`: the offset its first line starts at, and the one past its last.
fn row_span(text: &str, index: usize, position: usize) -> Result<(usize, usize), RegisterError> {
    let mut offset = 0_usize;
    let mut entries = 0_usize;
    let mut rows = 0_usize;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        let starts_entry = line.starts_with(ENTRY_START);
        if starts_entry {
            entries = entries.saturating_add(1);
            rows = 0;
        }
        let starts_row = !starts_entry && line.starts_with("      - ");
        if starts_row {
            rows = rows.saturating_add(1);
        }
        let in_row = entries == index.saturating_add(1) && rows == position.saturating_add(1);
        // A row's later lines are its fields, deeper than the `results:` or `blocked:` line that ends the list.
        if let Some(first) = start
            && !(in_row && line.starts_with("        "))
        {
            return Ok((first, offset));
        }
        if start.is_none() && in_row && starts_row {
            start = Some(offset);
        }
        offset = offset.saturating_add(line.len());
    }
    start.map(|first| (first, offset)).ok_or(RegisterError::Layout(index))
}

/// Whether `held` and `seen` may be one place in all but the browser's version.
///
/// Every field both give agrees, but for the version and when it was first seen, and the driver settings are the same.
/// A row naming more than the other -- the device, say -- tells of the same place in more detail, so its answer bears
/// on the other's releases; one differing in a field both give, the OS say, is a place of its own.
fn alike_but_version(held: &BTreeMap<String, String>, seen: &BTreeMap<String, String>) -> bool {
    held.get(ENVIRONMENT) == seen.get(ENVIRONMENT)
        && seen
            .iter()
            .filter(|(field, _)| *field != BROWSER_VERSION && !FIRST_SEEN.contains(&field.as_str()))
            .all(|(field, value)| held.get(field).is_none_or(|other| other == value))
}

/// Whether another entry through `interface` than number `index` records `seen` from a release `versions` takes in.
///
/// The row must be alike `seen` in all but the browser's version. That release answered otherwise, so a range across it
/// would claim it did not. An entry through another interface answers another question, so it says nothing either way.
fn contradicted(
    entries: &[Entry],
    index: usize,
    interface: &str,
    seen: &BTreeMap<String, String>,
    versions: &str,
) -> bool {
    entries
        .iter()
        .enumerate()
        .filter(|(position, entry)| *position != index && entry.interface == interface)
        .flat_map(|(_, entry)| &entry.seen)
        .any(|row| {
            alike_but_version(row, seen) && row.get(BROWSER_VERSION).is_some_and(|held| overlaps(held, versions))
        })
}

/// `text` with each other entry's range across `seen`'s release split into a row for each of its ends.
///
/// The rows split are those of an entry through `interface` other than number `index` that record a range of releases
/// taking in `seen`'s, and are alike `seen` but for the version.
///
/// `seen`, just filed under entry `index`, is a release measured answering otherwise, and a range only the claim that
/// the releases between its ends answered as they did, so the claim gives way. The two rows are what filing the
/// sightings in the other order leaves, as [`contradicted`] then keeps the range from being made, so one release has
/// one answer whichever is filed first. Both rows keep the range's other fields, its first day and run among them.
fn split_ranges(
    mut text: String,
    index: usize,
    interface: &str,
    seen: &BTreeMap<String, String>,
) -> Result<String, RegisterError> {
    let Some(given) = seen.get(BROWSER_VERSION) else {
        return Ok(text);
    };
    let across = |row: &BTreeMap<String, String>| {
        alike_but_version(row, seen)
            && row
                .get(BROWSER_VERSION)
                .is_some_and(|held| held.contains(RANGE) && takes_in(held, given))
    };
    // Each split leaves two rows naming one release each, which no later pass splits again, so the loop ends.
    loop {
        let Ok(file) = serde_saphyr::from_str::<File>(&text) else {
            return Err(RegisterError::Unwritable(index));
        };
        let found = file
            .signatures
            .iter()
            .enumerate()
            .filter(|(other, entry)| *other != index && entry.interface == interface)
            .find_map(|(other, entry)| entry.seen.iter().position(across).map(|position| (other, position)));
        let Some((other, position)) = found else {
            return Ok(text);
        };
        text = split_row(&text, &file, other, position)?;
    }
}

/// `text` with row `position` of entry `index`, recording a range, made two rows, one for each end of it.
///
/// `file` is what `text` reads as. The first row names the range's first release, and a copy after it names its last.
///
/// It is refused where the row's text is not laid out as this server writes one, or the update would not read back as
/// just that change.
fn split_row(text: &str, file: &File, index: usize, position: usize) -> Result<String, RegisterError> {
    let row = file
        .signatures
        .get(index)
        .and_then(|entry| entry.seen.get(position))
        .ok_or(RegisterError::Unwritable(index))?;
    let [first, last] = ends(row.get(BROWSER_VERSION).map_or("", String::as_str)).map(str::to_owned);
    let (start, end) = row_span(text, index, position)?;
    let lines = text.get(start..end).ok_or(RegisterError::Layout(index))?;
    let doubled = spliced(text, end, end, lines);
    let later = position.saturating_add(1);
    let updated = rewrite_version(
        &rewrite_version(&doubled, index, position, &first)?,
        index,
        later,
        &last,
    )?;
    let mut copy = row.clone();
    let _range: Option<String> = copy.insert(BROWSER_VERSION.to_owned(), last);
    let mut expected = file.clone();
    let rows = &mut expected
        .signatures
        .get_mut(index)
        .ok_or(RegisterError::Unwritable(index))?
        .seen;
    let kept = rows.get_mut(position).ok_or(RegisterError::Unwritable(index))?;
    let _was: Option<String> = kept.insert(BROWSER_VERSION.to_owned(), first);
    rows.insert(later, copy);
    reads_back_as(&updated, &expected, index)?;
    Ok(updated)
}

/// `text`, the file `file` reads as, with `seen` recorded as a sighting of its entry numbered `index`.
///
/// A row of the entry the same but for the browser's version is widened to a range taking in `seen`'s release, where
/// no other entry records a release inside that range answering otherwise; else, or where the file's layout around that
/// row is not one this can rewrite, `row`, the lines of `seen`, is added to the entry.
fn sighting(
    text: &str,
    file: &File,
    index: usize,
    seen: &BTreeMap<String, String>,
    row: &str,
) -> Result<(String, Outcome), RegisterError> {
    let entry = file.signatures.get(index).ok_or(RegisterError::Layout(index))?;
    let given = seen.get(BROWSER_VERSION).map_or("", String::as_str);
    let widening = entry
        .seen
        .iter()
        .enumerate()
        .filter(|(_, held)| widens(held, seen))
        .map(|(position, held)| {
            let versions = widened(held.get(BROWSER_VERSION).map_or("", String::as_str), given);
            (position, versions)
        })
        .find(|(_, versions)| !contradicted(&file.signatures, index, &entry.interface, seen, versions));
    if let Some((position, versions)) = widening
        && let Ok(updated) = widen_row(text, file, index, position, &versions)
    {
        return Ok((updated, Outcome::Widened(entry.label.clone(), versions)));
    }
    let updated = insert_row(text, index, row)?;
    reads_back(&updated, file, index)?;
    Ok((updated, Outcome::Sighted(entry.label.clone())))
}

/// `text`, the file `file` reads as, with the browser version of row `position` of entry `index` written as `versions`.
///
/// It is refused where the row's `browser_version` line is not where this server writes one, or the update would not
/// read back as the file with only that one value changed.
fn widen_row(text: &str, file: &File, index: usize, position: usize, versions: &str) -> Result<String, RegisterError> {
    let updated = rewrite_version(text, index, position, versions)?;
    let mut expected = file.clone();
    let row = expected
        .signatures
        .get_mut(index)
        .and_then(|entry| entry.seen.get_mut(position))
        .ok_or(RegisterError::Unwritable(index))?;
    let _was: Option<String> = row.insert(BROWSER_VERSION.to_owned(), versions.to_owned());
    reads_back_as(&updated, &expected, index)?;
    Ok(updated)
}

/// `text` with the browser version of row `position` of entry `index` written as `versions`.
fn rewrite_version(text: &str, index: usize, position: usize, versions: &str) -> Result<String, RegisterError> {
    let (start, end, lead) = version_lines(text, index, position)?;
    let (before, rest) = text.split_at(start);
    let after = rest.get(end.saturating_sub(start)..).unwrap_or_default();
    let value = folded(&[lead, "browser_version: "].concat(), &quoted(versions), ROW_CONTINUED);
    Ok([before, &value, after].concat())
}

/// Check `updated` reads back as `expected`, the change made to entry `index`.
fn reads_back_as(updated: &str, expected: &File, index: usize) -> Result<(), RegisterError> {
    match serde_saphyr::from_str::<File>(updated) {
        Ok(after) if after == *expected => Ok(()),
        _ => Err(RegisterError::Unwritable(index)),
    }
}

/// Where the `browser_version` field of row `position` of entry `index` is in `text`.
///
/// That is the offset its first line starts at, the offset just past its last, and what its first line leads with, the
/// row's own lead or a field's.
fn version_lines(text: &str, index: usize, position: usize) -> Result<(usize, usize, &'static str), RegisterError> {
    let mut offset = 0_usize;
    let mut entries = 0_usize;
    let mut rows = 0_usize;
    let mut found: Option<(usize, &'static str)> = None;
    for line in text.split_inclusive('\n') {
        let starts_entry = line.starts_with(ENTRY_START);
        if starts_entry {
            entries = entries.saturating_add(1);
            rows = 0;
        }
        if !starts_entry && line.starts_with("      - ") {
            rows = rows.saturating_add(1);
        }
        let in_row = entries == index.saturating_add(1) && rows == position.saturating_add(1);
        if let Some((start, lead)) = found
            && !(in_row && line.starts_with(ROW_CONTINUED))
        {
            return Ok((start, offset, lead));
        }
        if found.is_none() && in_row {
            found = ["      - ", "        "]
                .into_iter()
                .find(|lead| {
                    line.strip_prefix(lead)
                        .is_some_and(|field| field.starts_with("browser_version:"))
                })
                .map(|lead| (offset, lead));
        }
        offset = offset.saturating_add(line.len());
    }
    found
        .map(|(start, lead)| (start, offset, lead))
        .ok_or(RegisterError::Layout(index))
}

/// Check every field of `submission` is one the registry can hold, as the layout the text is written in needs.
///
/// What it gives back is each field of the row whose value is outside the set the registry names for it.
fn validate(submission: &Submission) -> Result<Vec<&'static str>, RegisterError> {
    if !is_name(&submission.interface) {
        return Err(RegisterError::Interface);
    }
    check_text("label", &submission.label)?;
    let results = &submission.results.0;
    if submission.blocked {
        if !results.is_empty() {
            return Err(RegisterError::Blocked);
        }
        check_text("reason", &submission.reason)?;
    } else {
        if !submission.reason.is_empty() {
            return Err(RegisterError::Blocked);
        }
        let plain = results.iter().all(|(name, value)| is_name(name) && is_value(value));
        let distinct = submission.results.by_name().len() == results.len();
        if results.is_empty() || results.len() > MAX_RESULTS || !plain || !distinct {
            return Err(RegisterError::Results);
        }
    }
    let row: serde_json::Map<String, Value> = submission
        .seen
        .iter()
        .map(|(field, value)| (field.clone(), Value::String(value.clone())))
        .collect();
    let sighting = Sighting::read(&Value::Object(row))?;
    for (field, value) in &submission.seen {
        check_text(field, value)?;
    }
    Ok(sighting.others())
}

/// Whether `text` is a name: a letter, then up to [`MAX_NAME`] letters, digits, `_`, `.` and `-` in all.
fn is_name(text: &str) -> bool {
    text.len() <= MAX_NAME
        && text.chars().next().is_some_and(|first| first.is_ascii_alphabetic())
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_.-".contains(character))
}

/// Whether `text` is a plain value: 1 to [`MAX_VALUE`] letters, digits, `?`, `_`, `.`, `+` and `-`.
fn is_value(text: &str) -> bool {
    (1..=MAX_VALUE).contains(&text.len())
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "?_.+-".contains(character))
}

/// Check `text`, the value of `field`, is free text the registry can quote.
fn check_text(field: &str, text: &str) -> Result<(), RegisterError> {
    let length = text.chars().count();
    if length == 0 || length > MAX_TEXT || text.chars().any(char::is_control) {
        return Err(RegisterError::Text(field.to_owned()));
    }
    Ok(())
}

/// `text` as a YAML double-quoted scalar, in ASCII alone.
///
/// The registry is a tracked file, which holds ASCII only, so a character past ASCII -- an accent in a label, say -- is
/// written as YAML's `\u` or `\U` escape for it, which reads back as the same character.
fn quoted(text: &str) -> String {
    let body: String = text
        .chars()
        .map(|character| match character {
            '\\' => "\\\\".to_owned(),
            '"' => "\\\"".to_owned(),
            ascii if ascii.is_ascii() => ascii.to_string(),
            wide if u32::from(wide) > 0xffff => format!("\\U{:08x}", u32::from(wide)),
            other => format!("\\u{:04x}", u32::from(other)),
        })
        .collect();
    format!("\"{body}\"")
}

/// `lead` then the double-quoted scalar `quoted`, on lines no wider than [`LINE_WIDTH`] that carry on after `indent`.
///
/// A line break inside a double-quoted scalar reads back as one space, and the indentation after it is dropped, so the
/// scalar is broken only at a space with no space beside it: a break in a run of spaces would read back without the
/// rest of the run. A word too long to fit, or text with no such space, runs past the width instead.
fn folded(lead: &str, quoted: &str, indent: &str) -> String {
    let mut words = quoted.split(' ');
    let mut previous = words.next().unwrap_or_default();
    let mut text = [lead, previous].concat();
    let mut width = text.len();
    for word in words {
        let breakable = !previous.is_empty() && !word.is_empty();
        if breakable && width.saturating_add(1).saturating_add(word.len()) > LINE_WIDTH {
            text.push('\n');
            text.push_str(indent);
            width = indent.len();
        } else {
            text.push(' ');
            width = width.saturating_add(1);
        }
        text.push_str(word);
        width = width.saturating_add(word.len());
        previous = word;
    }
    text.push('\n');
    text
}

/// The lines of `row` as an item of an entry's `seen` list, its fields in the registry's order.
///
/// A value from a field's fixed set is written bare, and every other value quoted, `others` among them: a value the
/// registry has no name for is free text, which may not read back as itself bare -- `null`, say, or `a: b`.
fn row_text(row: &BTreeMap<String, String>, others: &[&str]) -> String {
    let mut lines = String::default();
    for field in ROW_ORDER {
        if let Some(value) = row.get(field) {
            let lead = if lines.is_empty() { "      - " } else { "        " };
            let start = [lead, field, ": "].concat();
            if ENUMERATED.contains(&field) && !others.contains(&field) {
                lines.push_str(&[&start, value.as_str(), "\n"].concat());
            } else {
                lines.push_str(&folded(&start, &quoted(value), ROW_CONTINUED));
            }
        }
    }
    lines
}

/// `text` with `row` inserted at the end of the `seen` list of its entry numbered `index`.
///
/// An entry's `seen` list ends where its `results:` or, for a withheld interface, its `blocked:` line starts.
fn insert_row(text: &str, index: usize, row: &str) -> Result<String, RegisterError> {
    let mut offset = 0_usize;
    let mut entries = 0_usize;
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        let starts_entry = line.starts_with(ENTRY_START);
        if starts_entry {
            inside = entries == index;
            entries = entries.saturating_add(1);
        }
        let ends_seen = line.starts_with("    results:") || line.starts_with("    blocked:");
        if inside && !starts_entry && ends_seen {
            let (before, after) = text.split_at(offset);
            return Ok([before, row, after].concat());
        }
        offset = offset.saturating_add(line.len());
    }
    Err(RegisterError::Layout(index))
}

/// `text` with `submission`, seen at `row`, appended as a new entry.
fn append_entry(text: &str, submission: &Submission, row: &str) -> String {
    let mut updated = text.to_owned();
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    let label = folded("    label: ", &quoted(&submission.label), CONTINUED);
    updated.push_str(
        &[
            ENTRY_START,
            " ",
            &submission.interface,
            "\n",
            &label,
            "    seen:\n",
            row,
        ]
        .concat(),
    );
    if submission.blocked {
        updated.push_str("    blocked: true\n");
        updated.push_str(&folded("    reason: ", &quoted(&submission.reason), CONTINUED));
    } else {
        updated.push_str("    results:\n");
        for (name, value) in &submission.results.0 {
            updated.push_str(&["      ", name, ": ", &quoted(value), "\n"].concat());
        }
    }
    updated
}
