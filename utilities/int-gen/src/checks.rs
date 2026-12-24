//! Render `CHECKS.md`, the catalogue of every check this repo runs.
//!
//! The source of truth is the task tables of every `.mise/config*.toml`, read as plain TOML rather than through
//! `mise tasks`: mise loads only the configs its `MISE_ENV` and the host OS select, and the document has to come out
//! identical whichever lane renders it. A check is any task the `check` / `check:<lang>` aggregates reach through
//! `depends`, plus any task named as a check that nothing reaches, which the document marks as run by hand. Each check
//! is filed under the tool its `run` body invokes -- the first command that is not shell plumbing -- or under the
//! shell-script section when it invokes none. Where a check's configuration is a set of rules this repo writes, every
//! rule is listed too, with the name and description its rule file gives it.
#![expect(
    clippy::single_call_fn,
    reason = "each helper is one named step of the render, kept separate so the steps read one at a time"
)]

use core::iter::Peekable;
use core::str::Chars;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use command_error::CommandExt as _;
use fs_err as fs;
use regex::Regex;
use serde::Deserialize as _;

use crate::Error;

/// The line width the rendered document wraps to, which is the repo-wide editorconfig limit.
const WIDTH: usize = 120;

/// The section heading for checks whose `run` body invokes no tool beyond shell plumbing.
const SHELL_SECTION: &str = "Shell-script checks";

/// Commands that only move data around a check rather than performing it.
///
/// A command word in this list ends the search through that command, so its arguments are never mistaken for the tool:
/// in `git ls-files | xargs <tool>` the tool is the one `xargs` runs, and a body built only from these is a shell
/// script.
const PLUMBING: &[&str] = &[
    ":",
    "cat",
    "cd",
    "command",
    "coreutils",
    "cp",
    "cut",
    "echo",
    "exit",
    "export",
    "false",
    "find",
    "gh",
    "git",
    "goawk",
    "jaq",
    "jq",
    "local",
    "ls",
    "mise",
    "mkdir",
    "mv",
    "printf",
    "read",
    "return",
    "rg",
    "rm",
    "set",
    "shift",
    "sort",
    "tr",
    "true",
    "yq",
];

/// Shell words that introduce a command rather than being one, so the search continues past them.
const PREFIXES: &[&str] = &[
    "!", "(", ")", "do", "done", "elif", "else", "esac", "fi", "if", "then", "until", "while", "{", "}",
];

/// What a quoted or escaped part of a `case` pattern word is recorded as.
///
/// It starts the word, so a `#` later in it is not a comment, and it keeps the word from spelling `esac`, which quoting
/// stops the shell reading as the reserved word.
const QUOTED: char = '\0';

/// The section of the repo's own multi-check binary, whose rules are its check modules rather than any config.
const REPO_CHECK: &str = "et-int-repo-check";

/// Where that binary's `main` and check modules live.
const REPO_CHECK_SRC: &str = "utilities/repo-check/src";

/// Where the trees a generator owns are declared.
const GENERATED_TREES: &str = "config/generated-trees.toml";

/// Where the schemas are matched to the files each one checks.
pub const SCHEMA_CONFIG: &str = "config/taplo.toml";

/// Configs a tool finds by itself, from the repo root or an `[env]` variable, rather than through its command line.
const IMPLICIT_CONFIGS: &[(&str, &[&str])] = &[
    ("cargo clippy", &["Cargo.toml", "config/clippy.toml"]),
    ("cargo fmt", &[".rustfmt.toml"]),
    ("dprint", &[".dprint.jsonc", "config/dprint.jsonc"]),
    ("editorconfig-checker", &[".editorconfig"]),
    ("ruff", &["ruff.toml"]),
    ("semgrep", &[".semgrepignore"]),
    ("taplo", &["config/taplo.toml"]),
];

/// The lint groups, which name a set of lints and have no entry of their own in the lint index.
const CLIPPY_GROUPS: &[&str] = &[
    "all",
    "cargo",
    "complexity",
    "correctness",
    "nursery",
    "pedantic",
    "perf",
    "restriction",
    "style",
    "suspicious",
];

/// For each check, the aggregates that list it in `depends`.
type Parents = BTreeMap<String, BTreeSet<String>>;

/// For each check, the `fix` and `fmt` passes that repair what it reports.
pub type Repairs = BTreeMap<String, BTreeSet<String>>;

/// One task as one config file declares it.
struct Task {
    name: String,
    env: String,
    description: String,
    body: String,
    depends: Vec<String>,
}

/// One check, merged from the definitions every env's config gives it.
struct Check<'tasks> {
    /// The section the check is filed under: the tool `primary` invokes, or the shell-script section.
    section: String,
    /// The definition the entry describes: the first, in config-file order, that invokes a tool.
    primary: &'tasks Task,
    /// Every definition filed under `section`, `primary` first.
    running: Vec<&'tasks Task>,
    /// What each definition in `running` invokes, which is where the configs its tool finds by itself come from.
    tools: BTreeSet<String>,
    /// The envs whose definition overrides a check that invokes a tool with one that invokes none.
    idle: Vec<&'tasks str>,
}

/// One rule this repo writes, with the description its rule file gives it.
struct Rule {
    name: String,
    description: String,
    /// The rule's documentation page, or empty for a rule whose description is all there is.
    link: String,
    /// The links [`file_links`] gives the rule, or empty for a rule with no file of its own.
    files: String,
    /// What the rule's path filters leave out, or empty for a rule that cannot carry any.
    exceptions: String,
    /// Whether the rule is a meta rule, one that checks the lint configuration rather than the code.
    meta: bool,
}

/// The rules one section's checks are configured with.
struct SectionRules {
    /// The deepest directory every rule file shares.
    location: String,
    rendered: String,
    count: usize,
    /// How many of `count` are meta rules.
    meta: usize,
}

/// What a single shell command contributed to the search for a check's tool.
enum Found {
    Tool(String),
    Nothing,
}

/// Render the whole document from the configs and rule files under `root`.
pub fn render(root: &Path) -> Result<String, Error> {
    let tasks = load_tasks(&root.join(".mise"))?;
    let (reached, parents) = reachable(&tasks, "check")?;
    let repairs = repairs(&tasks)?;
    let mut sections = group_checks(&tasks, &reached)?;
    let shell = sections.remove(SHELL_SECTION);

    let mut body = String::default();
    let mut rules = 0_usize;
    let mut meta = 0_usize;
    for (label, entries) in &sections {
        writeln!(body, "\n## `{label}`\n")?;
        let (count, section_meta) = render_section(&mut body, root, entries, &parents, &repairs)?;
        rules = rules.saturating_add(count);
        meta = meta.saturating_add(section_meta);
    }
    if let Some(entries) = &shell {
        writeln!(body, "\n## {SHELL_SECTION}\n")?;
        render_entries(&mut body, entries, &parents, &repairs)?;
    }

    let counts = Counts {
        checks: sections.values().chain(&shell).map(Vec::len).sum(),
        meta,
        repairs: repairs.len(),
        rules,
        shell: shell.as_ref().map_or(0, Vec::len),
        tools: sections.len(),
    };
    let today = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).date();
    let mut links: Vec<String> = sections
        .keys()
        .map(|label| format!("[`{label}`](#{})", anchor(label)))
        .collect();
    if shell.is_some() {
        links.push(format!("[{SHELL_SECTION}](#{})", anchor(SHELL_SECTION)));
    }
    let mut out = header(&counts, today, &links)?;
    out.push_str(&body);
    Ok(out)
}

/// The document's first line: what generated it, and the UTC day it did, which the freshness policy reads.
#[must_use]
pub fn generated_stamp(date: jiff::civil::Date) -> String {
    format!("Generated by the in-repo `et-int-gen` tool on {date}.")
}

/// The totals the document opens with.
struct Counts {
    checks: usize,
    meta: usize,
    repairs: usize,
    rules: usize,
    shell: usize,
    tools: usize,
}

/// File every check once under the tool its `run` body invokes, in name order within each section.
///
/// A check is a task the `check` aggregates reach, or one named as a check that nothing reaches. The aggregates
/// themselves, wrappers that only `mise run` other tasks, and tasks with no body of their own are left out. The
/// definitions several envs give one check become a single entry.
fn group_checks<'tasks>(
    tasks: &'tasks [Task],
    reached: &BTreeSet<String>,
) -> Result<BTreeMap<String, Vec<Check<'tasks>>>, Error> {
    let check_name = Regex::new("(?:^|[-:])check(?:$|[-:])|crosscheck")?;
    let mut checks: BTreeMap<&str, Check<'tasks>> = BTreeMap::new();
    for task in tasks {
        let aggregate = task.name == "check" || task.name.starts_with("check:");
        let wrapper = task.body.contains("mise run ");
        let listed = reached.contains(&task.name) || check_name.is_match(&task.name);
        if !listed || aggregate || wrapper || task.body.trim().is_empty() {
            continue;
        }
        let section = runner_label(&task.body)?;
        match checks.entry(&task.name) {
            Entry::Vacant(slot) => {
                let _filed: &mut Check<'tasks> = slot.insert(Check {
                    tools: BTreeSet::from([section.clone()]),
                    section,
                    primary: task,
                    running: vec![task],
                    idle: Vec::new(),
                });
            }
            Entry::Occupied(mut slot) => merge(slot.get_mut(), task, section),
        }
    }
    let mut sections: BTreeMap<String, Vec<Check<'tasks>>> = BTreeMap::new();
    for check in checks.into_values() {
        sections.entry(check.section.clone()).or_default().push(check);
    }
    Ok(sections)
}

/// Merge a later env's definition of a check into it, `section` being where that definition alone would be filed.
///
/// A check is filed under the tool of its first definition that invokes one. A later definition invoking no tool then
/// names its env as idle, one the check runs nothing in, rather than being filed as a second, shell-script check. A
/// definition invoking a tool while every earlier one invoked none takes the check over, leaving those earlier envs
/// idle. Any other is one more env the check runs in.
fn merge<'tasks>(check: &mut Check<'tasks>, task: &'tasks Task, section: String) {
    let invokes_tool = section != SHELL_SECTION;
    let filed_under_tool = check.section != SHELL_SECTION;
    match (invokes_tool, filed_under_tool) {
        (false, true) => check.idle.push(&task.env),
        (true, false) => {
            check.idle = check.running.iter().map(|earlier| earlier.env.as_str()).collect();
            check.running = vec![task];
            check.primary = task;
            check.tools = BTreeSet::from([section.clone()]);
            check.section = section;
        }
        (true, true) | (false, false) => {
            check.running.push(task);
            let _new_tool: bool = check.tools.insert(section);
        }
    }
}

/// Write one tool's checks and the rules they are configured with, returning how many rules and meta rules that is.
fn render_section(
    out: &mut String,
    root: &Path,
    entries: &[Check<'_>],
    parents: &Parents,
    repairs: &Repairs,
) -> Result<(usize, usize), Error> {
    render_entries(out, entries, parents, repairs)?;
    let rules = section_rules(root, entries)?;
    if !rules.rendered.is_empty() {
        writeln!(out, "\nRules, from `{}`:\n", rules.location)?;
        out.push_str(&rules.rendered);
    }
    Ok((rules.count, rules.meta))
}

/// The fragment a Markdown renderer gives a section's heading: lowercased, spaces as hyphens, punctuation dropped.
fn anchor(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter_map(|character| match character {
            ' ' => Some('-'),
            '-' | '_' => Some(character),
            _ if character.is_alphanumeric() => Some(character),
            _ => None,
        })
        .collect()
}

/// The document's opening, from its title to the paragraphs saying what it lists.
///
/// Between them come the line saying what generated it and when, its totals, and a link to each tool's section.
fn header(counts: &Counts, generated: jiff::civil::Date, links: &[String]) -> Result<String, Error> {
    let mut out = String::from("# Checks\n\n");
    writeln!(out, "{}\n", generated_stamp(generated))?;
    writeln!(out, "- **Checks:** {}", counts.checks)?;
    writeln!(out, "- **Tools:** {}", counts.tools)?;
    writeln!(out, "- **Shell-script checks:** {}", counts.shell)?;
    writeln!(out, "- **Checks with a repair pass:** {}", counts.repairs)?;
    writeln!(
        out,
        "- **Rules:** {} custom local rules, or non-default strict linter settings",
        counts.rules,
    )?;
    writeln!(
        out,
        "- **Meta rules:** {} of those rules are rules about rules\n",
        counts.meta,
    )?;
    out.push_str(&wrap("", "", &format!("**Jump to:** {}", links.join(", "))));
    out.push('\n');
    let intro = [
        "Every check is listed once across every `MISE_ENV`, filed under the tool it runs. Each entry names the envs",
        "whose configs declare it, any env that overrides it to run no tool, the aggregate that runs it as part of",
        "`mise run check`, the `fix` or `fmt` pass that repairs what it reports, where one does, and the config files",
        "it reads. `mise run fix` runs every such pass. The file is not held to its sources on every change: `mise run",
        "checks-md-check` fails only once the generation date above is more than 7 days old.",
    ];
    out.push_str(&wrap("", "", &intro.join(" ")));
    let meta = [
        "This repository even has rules about rules. A meta rule, marked `(meta)` below, checks the checks rather",
        "than the code: that a rule held to every file carries no exemption, in its config or in a suppression",
        "comment; that every policy is tested; that a rule's path filters say what they mean; that the duplication",
        "baseline only shrinks. Without them a check could be weakened quietly and still pass. A YAML rule is one",
        "when its `metadata` sets `meta: true`, and a Rego policy, with every rule in it, when its `METADATA`",
        "annotation does.",
    ];
    out.push('\n');
    out.push_str(&wrap("", "", &meta.join(" ")));
    let files = [
        "A rule this repository writes links to its file, and to the tests of that file where it has any. One whose",
        "config filters paths ends by saying whether it checks only the paths it names, whether it skips generated",
        "files, being any of the trees `config/generated-trees.toml` declares, and whether it skips any others.",
    ];
    out.push('\n');
    out.push_str(&wrap("", "", &files.join(" ")));
    Ok(out)
}

/// Whether a Rego policy is a meta policy: its package carries a `METADATA` annotation setting `meta: true`.
///
/// The annotation is OPA's own, a comment block opening with `# METADATA` whose remaining lines are YAML, so the marker
/// sits where OPA tooling already looks for a policy's metadata. Only a block above the `package` line annotates the
/// package: OPA lets a rule carry one too, and a rule-level `meta: true` must not mark every rule in the file. OPA
/// attaches the block across any blank lines before `package`, so they end the block without dropping it. The block is
/// parsed as YAML and read at `custom.meta`, so any YAML spelling of it counts.
pub fn rego_is_meta(source: &str) -> Result<bool, Error> {
    let mut annotated = false;
    let mut collecting = false;
    let mut annotation = Vec::new();
    for line in source.lines() {
        if line.starts_with("package ") {
            if !annotated {
                return Ok(false);
            }
            let yaml: serde_yaml::Value = serde_yaml::from_str(&annotation.join("\n"))?;
            let meta = yaml.get("custom").and_then(|custom| custom.get("meta"));
            return Ok(meta.and_then(serde_yaml::Value::as_bool).unwrap_or_default());
        }
        let Some(comment) = line.strip_prefix('#') else {
            collecting = false;
            continue;
        };
        if comment.trim() == "METADATA" {
            annotated = true;
            collecting = true;
            annotation.clear();
        } else if collecting {
            annotation.push(comment.strip_prefix(' ').unwrap_or(comment));
        } else {
            // A comment outside an annotation says nothing about meta.
        }
    }
    Ok(false)
}

/// Name the tool a `run` body invokes, or the shell-script section when it invokes none.
///
/// The search walks the body's commands in order and returns the first command word that is not shell plumbing. `cargo
/// <sub>` is reported with its subcommand, since each one is a different checker, and `cargo run -p <pkg>` as the
/// package it runs. An upper-case `$VAR` in command position is a tool the env hands over (`$MVN`), and a `$(...)`
/// substitution is searched like any other command.
pub fn runner_label(body: &str) -> Result<String, Error> {
    let assignment = Regex::new("^[A-Za-z_][A-Za-z0-9_]*=")?;
    let command_word = Regex::new("^[A-Za-z][A-Za-z0-9_.+-]*$")?;
    for command in commands(body) {
        if let Found::Tool(tool) = command_tool(&command, &assignment, &command_word)? {
            return Ok(tool);
        }
    }
    Ok(SHELL_SECTION.to_owned())
}

/// Every config file path a `run` body or its task's env names: `config/...` and the `.mise/` helper scripts.
pub fn config_paths(text: &str) -> Result<BTreeSet<String>, Error> {
    let path = Regex::new(r"(?:^|[^\w.-])((?:config/[\w./-]*\w)|(?:\.mise/[\w-]+\.(?:awk|jq|sh)))")?;
    Ok(path
        .captures_iter(text)
        .filter_map(|caps| caps.get(1))
        .map(|found| found.as_str().to_owned())
        .collect())
}

/// The summary line of every `deny` / `warn` rule in one Rego policy, in source order.
///
/// A rule's summary is the first line of the last top-level comment block before it within the same stretch of the
/// file -- the comments between the previous rule's closing brace and this rule. Every rule must have one: a rule with
/// no comment of its own is an error naming `file` and the rule's line, since the catalogue lists every rule by its
/// description.
pub fn rego_summaries(file: &str, source: &str) -> Result<Vec<String>, Error> {
    let mut summaries = Vec::new();
    let mut summary = String::default();
    let mut in_block = false;
    for (index, line) in source.lines().enumerate() {
        if let Some(comment) = line.strip_prefix('#') {
            if !in_block {
                comment.trim().clone_into(&mut summary);
            }
            in_block = true;
            continue;
        }
        in_block = false;
        if line.starts_with("deny") || line.starts_with("warn") {
            if summary.is_empty() {
                let line_number = index.saturating_add(1);
                return Err(Error::UndescribedRule(format!(
                    "{file}:{line_number}: rule has no summary comment; describe it in a comment directly above it"
                )));
            }
            summaries.push(core::mem::take(&mut summary));
        } else if line == "}" || line.starts_with("package ") {
            summary.clear();
        } else {
            // A helper definition between a rule's comment and the rule keeps that comment as the summary.
        }
    }
    Ok(summaries)
}

/// The checks `et-int-repo-check` runs, as the modules whose `run` its `main` calls, in the order it calls them.
///
/// A module only counts once `main` calls it, so a check written but not yet wired in is not reported as enforced.
pub fn repo_checks(main: &str) -> Result<Vec<String>, Error> {
    let call = Regex::new(r"\b([a-z_][a-z0-9_]*)::run\(")?;
    let mut checks: Vec<String> = Vec::new();
    for found in call.captures_iter(main).filter_map(|caps| caps.get(1)) {
        let module = found.as_str().to_owned();
        if !checks.contains(&module) {
            checks.push(module);
        }
    }
    Ok(checks)
}

/// A repo-check module's summary: the first line of its `//!` module doc.
pub fn rust_check_summary(file: &str, source: &str) -> Result<String, Error> {
    let summary = source
        .lines()
        .find_map(|line| line.strip_prefix("//!"))
        .map_or_default(str::trim);
    if summary.is_empty() {
        return Err(Error::UndescribedRule(format!(
            "{file}: check module has no summary; open it with a `//!` line describing the check"
        )));
    }
    Ok(summary.to_owned())
}

/// One repo-check module as a rule, named for its module the way its README names it.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of reading a section's rule files; kept beside the other per-format readers"
)]
fn rust_check_rule(root: &Path, path: &Path) -> Result<Rule, Error> {
    let stem = path.file_stem().and_then(|found| found.to_str()).unwrap_or_default();
    Ok(Rule {
        name: stem.replace('_', "-"),
        description: rust_check_summary(&relative_path(root, path), &fs::read_to_string(path)?)?,
        link: String::default(),
        files: file_links(root, path, stem)?,
        exceptions: String::default(),
        meta: false,
    })
}

/// The trees a generator owns, as [`GENERATED_TREES`] declares them, each with the configs required to skip it.
fn generated_trees(root: &Path) -> Result<BTreeMap<String, Vec<String>>, Error> {
    let declared: toml::Table = toml::from_str(&fs::read_to_string(root.join(GENERATED_TREES))?)?;
    let trees = declared.get("tree").and_then(toml::Value::as_table);
    Ok(trees.map_or_default(|named| {
        let required_in = |tree: &toml::Value| tree.get("required_in").map_or_default(strings);
        named
            .iter()
            .map(|(name, tree)| (name.clone(), required_in(tree)))
            .collect()
    }))
}

/// Say whether a rule skipping the `excluded` paths skips generated files, and whether it skips anything else.
///
/// A rule that is `limited` to paths it names says so first, since it passes over every other file as well.
///
/// A path is matched to one of the generated `trees` with or without the leading slash some tools anchor it by. Each
/// tree lists the configs required to skip it, the rest having no files of theirs in it, so the rules of `config` skip
/// generated files when they skip a whole tree and every one required of them, and some generated files when they
/// skip less.
#[must_use]
pub fn exceptions_note(
    config: &str,
    limited: bool,
    excluded: &[String],
    trees: &BTreeMap<String, Vec<String>>,
) -> String {
    let mut whole = BTreeSet::new();
    let mut part = false;
    let mut other = false;
    for path in excluded.iter().map(|path| path.trim_start_matches('/')) {
        let found = trees.keys().find_map(|tree| {
            let inside = path.strip_prefix(tree.as_str())?;
            (inside.is_empty() || inside.starts_with('/')).then_some((tree, inside))
        });
        match found {
            Some((tree, "" | "/**")) => whole.extend([tree]),
            Some(_) => part = true,
            None => other = true,
        }
    }
    let every_required = trees
        .iter()
        .filter(|(_, required_in)| required_in.iter().any(|required| required == config))
        .all(|(tree, _)| whole.contains(tree));
    let generated = if !whole.is_empty() && every_required {
        "generated files"
    } else {
        "some generated files"
    };
    let skipped = match (part || !whole.is_empty(), other) {
        (true, true) => format!("{generated} and other files"),
        (true, false) => format!("{generated} only"),
        (false, true) => "some files".to_owned(),
        (false, false) => "no files".to_owned(),
    };
    if !limited {
        format!("Skips {skipped}.")
    } else if excluded.is_empty() {
        "Checks only the paths it names.".to_owned()
    } else {
        format!("Checks only the paths it names, skipping {skipped}.")
    }
}

/// The links an entry gives to the rule file at `path` and to each file of cases the rule is tried against.
fn file_links(root: &Path, path: &Path, rule: &str) -> Result<String, Error> {
    let mut links = vec![format!("[rule]({})", relative_path(root, path))];
    for tests in test_files(path, rule)? {
        links.push(format!("[tests]({})", relative_path(root, &tests)));
    }
    Ok(format!("({})", links.join(", ")))
}

/// The files of cases that `rule`, which the rule file at `path` defines, is tried against.
///
/// Each kind of rule keeps them in one place: a policy's `<stem>_test.rego` beside it, a `tests` directory beside the
/// rules' own holding `<rule>.yaml`, or a `<rules>-tests` directory holding `<stem>.<language>.yaml`.
fn test_files(path: &Path, rule: &str) -> Result<Vec<PathBuf>, Error> {
    let dir = path.parent().unwrap_or(path);
    let stem = path.file_stem().and_then(|found| found.to_str()).unwrap_or_default();
    let mut found = vec![
        dir.join(format!("{stem}_test.rego")),
        dir.with_file_name("tests").join(format!("{rule}.yaml")),
    ];
    found.retain(|candidate| candidate.is_file());
    let mut cases = dir.as_os_str().to_owned();
    cases.push("-tests");
    if Path::new(&cases).is_dir() {
        let prefix = format!("{stem}.");
        for entry in fs::read_dir(&cases)? {
            let case = entry?;
            if case.file_name().to_string_lossy().starts_with(&prefix) {
                found.push(case.path());
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Fail unless a rule's description field is present and non-empty.
fn described(file: &Path, rule: &str, field: &str, value: &str) -> Result<(), Error> {
    if value.trim().is_empty() {
        let file = file.display();
        Err(Error::UndescribedRule(format!(
            "{file}: rule `{rule}` has no `{field}` describing it"
        )))
    } else {
        Ok(())
    }
}

/// Wrap `text` to the document width, the first line behind `first` and every later line behind `rest`.
#[must_use]
pub fn wrap(first: &str, rest: &str, text: &str) -> String {
    let mut out = String::default();
    let mut line = first.to_owned();
    let mut prefix_len = first.len();
    let mut empty = true;
    for word in text.split_whitespace() {
        let needed = line.len().saturating_add(1).saturating_add(word.len());
        if !empty && needed > WIDTH {
            // A continuation line must not open with a Markdown block marker, or it starts a new list item, quote or
            // heading; the word before it moves down too so the marker is never first. The word before also moves down
            // when the two are the whole of one code span a line can hold, so a search for a two-word name finds it.
            let one_span = |last: &str| {
                let together = needed.saturating_sub(line.len()).saturating_add(last.len());
                half_span(last) && half_span(word) && rest.len().saturating_add(together) <= WIDTH
            };
            let carried = match line.rsplit_once(' ') {
                Some((head, last)) if (starts_block(word) || one_span(last)) && head.len() > prefix_len => {
                    let last = last.to_owned();
                    line.truncate(head.len());
                    last
                }
                Some(_) | None => String::default(),
            };
            out.push_str(line.trim_end());
            out.push('\n');
            rest.clone_into(&mut line);
            prefix_len = rest.len();
            empty = carried.is_empty();
            line.push_str(&carried);
        }
        if !empty {
            line.push(' ');
        }
        line.push_str(word);
        empty = false;
    }
    out.push_str(line.trim_end());
    out.push('\n');
    out
}

/// Whether a word opens or closes a code span without doing both, going by its odd number of backticks.
fn half_span(word: &str) -> bool {
    !word.matches('`').count().is_multiple_of(2)
}

/// Whether a word would open a Markdown block -- a list item, quote or heading -- if it began a line.
fn starts_block(word: &str) -> bool {
    let ordinal = word
        .strip_suffix(['.', ')'])
        .is_some_and(|number| !number.is_empty() && number.chars().all(|digit| digit.is_ascii_digit()));
    matches!(word, "+" | "-" | "*" | ">") || word.starts_with('#') || ordinal
}

/// Read every task from every `config*.toml` in `mise_dir`, in file order.
fn load_tasks(mise_dir: &Path) -> Result<Vec<Task>, Error> {
    let mut files: Vec<_> = fs::read_dir(mise_dir)?
        .map(|entry| entry.map(|found| found.path()))
        .collect::<Result<_, _>>()?;
    files.sort();
    let mut tasks = Vec::new();
    for file in files {
        let Some(file_name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(env) = file_name
            .strip_prefix("config")
            .and_then(|rest| rest.strip_suffix(".toml"))
        else {
            continue;
        };
        // A mise local override is untracked and per-machine, so its tasks must never reach the committed catalogue.
        if env == ".local" || has_extension(Path::new(env), "local") {
            continue;
        }
        let env = env.strip_prefix('.').unwrap_or("default").to_owned();
        let table: toml::Table = toml::from_str(&fs::read_to_string(&file)?)?;
        let Some(defined) = table.get("tasks").and_then(toml::Value::as_table) else {
            continue;
        };
        for (name, value) in defined {
            tasks.push(task(name, &env, value));
        }
    }
    Ok(tasks)
}

/// Build one task from its TOML value: a full table, or the `name = "command"` shorthand.
fn task(name: &str, env: &str, value: &toml::Value) -> Task {
    let text = |key: &str| value.get(key).map_or_default(strings).join("\n");
    let mut body = value.as_str().map_or_else(|| text("run"), str::to_owned);
    let windows = text("run_windows");
    if !windows.is_empty() {
        body.push('\n');
        body.push_str(&windows);
    }
    let env_values = value.get("env").and_then(toml::Value::as_table).map(|table| {
        table
            .values()
            .filter_map(toml::Value::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    });
    if let Some(env_values) = env_values {
        body.push('\n');
        body.push_str(&env_values);
    }
    Task {
        name: name.to_owned(),
        env: env.to_owned(),
        description: text("description"),
        body,
        depends: value.get("depends").map_or_default(strings),
    }
}

/// The strings a TOML value holds: itself, each string of an array, or each `task` of an array of tables.
fn strings(value: &toml::Value) -> Vec<String> {
    if let Some(single) = value.as_str() {
        return vec![single.to_owned()];
    }
    value.as_array().map_or_default(|items| {
        items
            .iter()
            .filter_map(|item| item.as_str().or_else(|| item.get("task").and_then(toml::Value::as_str)))
            .map(str::to_owned)
            .collect()
    })
}

/// Map each check to the repair passes the `fix` and `fmt` aggregates run for it.
fn repairs(tasks: &[Task]) -> Result<Repairs, Error> {
    let names: BTreeSet<&str> = tasks.iter().map(|task| task.name.as_str()).collect();
    let mut passes: BTreeSet<String> = BTreeSet::new();
    for root in ["fix", "fmt"] {
        let (reached, _) = reachable(tasks, root)?;
        passes.extend(reached.into_iter().filter(|name| {
            tasks
                .iter()
                .any(|task| task.name == *name && !task.body.trim().is_empty())
        }));
    }
    pair_repairs(&names, &passes)
}

/// Pair each check among `names` with the repair `passes` that fix what it reports, wholly or in part.
///
/// The pairing is by name: `<tool>-fmt-check` with `<tool>-fmt`, and `<tool>-check` with `<tool>`, `<tool>-fix` and
/// `<tool>-fmt` -- the last only while no `<tool>-fmt-check` claims it, so `cargo-check` is not credited to `cargo-
/// fmt`. A check no pass pairs with is left out, but a pass no check pairs with is an error: its output would go
/// unverified.
pub fn pair_repairs(names: &BTreeSet<&str>, passes: &BTreeSet<String>) -> Result<Repairs, Error> {
    let mut repairs = Repairs::new();
    for check in names {
        let Some(stem) = check.strip_suffix("-check") else {
            continue;
        };
        let candidates = if stem.ends_with("-fmt") {
            vec![stem.to_owned()]
        } else {
            let mut own = vec![stem.to_owned(), format!("{stem}-fix")];
            if !names.contains(format!("{stem}-fmt-check").as_str()) {
                own.push(format!("{stem}-fmt"));
            }
            own
        };
        let found: BTreeSet<String> = candidates.into_iter().filter(|pass| passes.contains(pass)).collect();
        if !found.is_empty() {
            let _first: Option<BTreeSet<String>> = repairs.insert((*check).to_owned(), found);
        }
    }
    let unchecked: Vec<String> = passes
        .iter()
        .filter(|pass| !repairs.values().any(|found| found.contains(*pass)))
        .map(|pass| format!("`{pass}`"))
        .collect();
    if !unchecked.is_empty() {
        return Err(Error::UncheckedRepair(format!(
            "`fix` or `fmt` runs {}, which no check pairs with by name: add the check, or take the pass out",
            unchecked.join(", "),
        )));
    }
    Ok(repairs)
}

/// Every task the aggregates named `root` or `root:<x>` run, and for each one the aggregates listing it in `depends`.
///
/// The search descends only through aggregates -- tasks with no `run` of their own, which only group other tasks -- so
/// a check's own prerequisites (the generator a drift check reruns first) are not mistaken for checks.
fn reachable(tasks: &[Task], root: &str) -> Result<(BTreeSet<String>, Parents), Error> {
    let names: BTreeSet<&str> = tasks.iter().map(|task| task.name.as_str()).collect();
    let mut depends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for task in tasks.iter().filter(|task| task.body.trim().is_empty()) {
        depends
            .entry(&task.name)
            .or_default()
            .extend(task.depends.iter().map(String::as_str));
    }
    let mut queue: Vec<String> = names
        .iter()
        .filter(|name| **name == root || name.strip_prefix(root).is_some_and(|rest| rest.starts_with(':')))
        .map(|name| (*name).to_owned())
        .collect();
    let mut reached: BTreeSet<String> = queue.iter().cloned().collect();
    let mut parents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    while let Some(parent) = queue.pop() {
        for pattern in depends.get(parent.as_str()).into_iter().flatten() {
            let glob = Regex::new(&format!("^{}$", regex::escape(pattern).replace(r"\*", ".*")))?;
            for child in names.iter().filter(|name| glob.is_match(name)) {
                let _first_parent: bool = parents.entry((*child).to_owned()).or_default().insert(parent.clone());
                if reached.insert((*child).to_owned()) {
                    queue.push((*child).to_owned());
                }
            }
        }
    }
    Ok((reached, parents))
}

/// Split a shell body into its commands, each a list of words with the shell's quoting removed.
///
/// Commands end at an unquoted newline, `;`, `|`, `||` or `&&`. A `$(...)` substitution stays one word, operators
/// and all, so it can be searched as a command of its own, and a `#` that starts a word comments out the rest of the
/// line. The pattern of each `case` arm, which follows the `case ... in` header or the `;;` ending the arm before,
/// is dropped.
fn commands(body: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut word = String::default();
    let mut quote = None;
    let mut inner_quote = None;
    let mut depth = 0_usize;
    let mut chars = body.chars().peekable();
    while let Some(current) = chars.next() {
        if let Some(open) = quote {
            if current == open {
                quote = None;
            } else {
                word.push(current);
            }
            continue;
        }
        if current == '$' && chars.peek() == Some(&'(') {
            depth = depth.saturating_add(1);
            word.push(current);
            continue;
        }
        if depth > 0 {
            in_substitution(current, &mut depth, &mut inner_quote);
            word.push(current);
            continue;
        }
        match current {
            '\'' | '"' => quote = Some(current),
            '#' if word.is_empty() => {
                let _comment_end: Option<char> = chars.find(|skipped| *skipped == '\n');
                end_command(&mut commands, &mut words, &mut word);
            }
            '\n' | ';' | '|' | '&' | ' ' | '\t' => separate(current, &mut chars, &mut commands, &mut words, &mut word),
            _ => word.push(current),
        }
    }
    end_command(&mut commands, &mut words, &mut word);
    commands
}

/// Track one character of a `$(...)` substitution: the quotes it opens and closes, and the `)` that closes it.
///
/// Quotes inside the substitution shield a `)` they contain from closing it.
fn in_substitution(current: char, depth: &mut usize, inner_quote: &mut Option<char>) {
    if *inner_quote == Some(current) {
        *inner_quote = None;
    } else if inner_quote.is_none() && matches!(current, '\'' | '"') {
        *inner_quote = Some(current);
    } else if inner_quote.is_none() && current == ')' {
        *depth = depth.saturating_sub(1);
    } else {
        // Any other character is part of the substitution's text.
    }
}

/// Close the word at an unquoted separator, and the command with it unless the separator is a blank.
///
/// A `case ... in` header, and the `;;`, `;&` or `;;&` that ends an arm, are each followed by an arm's pattern, which
/// is skipped.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of `commands`; kept separate to hold its complexity down"
)]
fn separate(
    current: char,
    chars: &mut Peekable<Chars<'_>>,
    commands: &mut Vec<Vec<String>>,
    words: &mut Vec<String>,
    word: &mut String,
) {
    end_word(words, word);
    let arm_end = current == ';' && chars.next_if(|next| matches!(next, ';' | '&')).is_some();
    if arm_end {
        let _fallthrough: Option<char> = chars.next_if_eq(&'&');
    }
    if arm_end || is_case_header(words) {
        end_command(commands, words, word);
        skip_case_pattern(chars);
    } else if !matches!(current, ' ' | '\t') {
        end_command(commands, words, word);
    } else {
        // A blank only separates words.
    }
}

/// Whether the words so far are a `case ... in` header, with `case` in command position.
///
/// Only the shell words that introduce a command, or `time`, may precede `case`; after any other word, such as `echo
/// case x in`, it is an ordinary argument.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of `separate`; kept separate to hold its complexity down"
)]
fn is_case_header(words: &[String]) -> bool {
    let mut reversed = words.iter().rev();
    reversed.next().is_some_and(|last| last == "in")
        && reversed.nth(1).is_some_and(|keyword| keyword == "case")
        && reversed.all(|prefix| prefix == "time" || PREFIXES.contains(&prefix.as_str()))
}

/// Consume the pattern of a `case` arm through the `)` that ends it, or the `esac` that closes the `case` instead.
///
/// A pattern names no command, and its `|` alternatives would otherwise split it into commands the tool search reads:
/// `main | release)` would report a tool called `main`. A backslash takes the character after it literally, so `\)`
/// does not end the pattern. The separator after `esac` is left for the caller, which ends the command at it.
fn skip_case_pattern(chars: &mut Peekable<Chars<'_>>) {
    let mut pattern = String::default();
    while let Some(current) = chars.next() {
        match current {
            '\'' | '"' | '\\' | '$' => {
                skip_quoted(current, chars);
                pattern.push(QUOTED);
            }
            ')' => return,
            '#' if pattern.is_empty() => {
                let _comment_end: Option<char> = chars.find(|skipped| *skipped == '\n');
            }
            _ if is_word_boundary(current) => pattern.clear(),
            _ => pattern.push(current),
        }
        if closes_case(&pattern, chars.peek()) {
            return;
        }
    }
}

/// Consume what an opening quote, a backslash or a `$` takes out of a pattern's literal text.
///
/// A quote runs through its matching quote, a backslash takes the one character after it, and a `$(` runs through the
/// `)` closing the substitution, so none of the `)` inside ends the arm's pattern.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of `skip_case_pattern`; kept separate to hold its complexity down"
)]
fn skip_quoted(opener: char, chars: &mut Peekable<Chars<'_>>) {
    match opener {
        '\\' => {
            let _literal: Option<char> = chars.next();
        }
        '"' => skip_double_quoted(chars),
        '$' => {
            if chars.next_if_eq(&'(').is_some() {
                skip_substitution(chars);
            }
        }
        _ => {
            let _closing: Option<char> = chars.find(|next| *next == opener);
        }
    }
}

/// Consume a double-quoted string through its closing quote, where a backslash keeps the next `"` from closing it.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of `skip_quoted`; kept separate to hold its complexity down"
)]
fn skip_double_quoted(chars: &mut Peekable<Chars<'_>>) {
    while let Some(current) = chars.next() {
        if current == '"' {
            return;
        }
        if current == '\\' {
            let _escaped: Option<char> = chars.next();
        }
    }
}

/// Consume a `$(...)` substitution after its opening `(`, through the `)` closing it.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of `skip_quoted`; kept separate to hold its complexity down"
)]
fn skip_substitution(chars: &mut Peekable<Chars<'_>>) {
    let mut depth = 1_usize;
    let mut inner_quote = None;
    while depth > 0 {
        let Some(current) = chars.next() else {
            return;
        };
        if current == '$' && inner_quote.is_none() && chars.peek() == Some(&'(') {
            depth = depth.saturating_add(1);
        } else {
            in_substitution(current, &mut depth, &mut inner_quote);
        }
    }
}

/// Whether `pattern` is the `esac` closing a `case`: the whole unquoted word, so the next character ends it.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of `skip_case_pattern`; kept separate to hold its complexity down"
)]
fn closes_case(pattern: &str, next: Option<&char>) -> bool {
    pattern == "esac" && next.is_none_or(|following| is_word_boundary(*following))
}

/// Whether an unquoted character ends a word: a blank, or a shell operator character.
const fn is_word_boundary(current: char) -> bool {
    current.is_whitespace() || matches!(current, ';' | '&' | '|')
}

/// Close the word being built, if any.
fn end_word(words: &mut Vec<String>, word: &mut String) {
    if !word.is_empty() {
        words.push(core::mem::take(word));
    }
}

/// Close the word and the command being built, if any.
fn end_command(commands: &mut Vec<Vec<String>>, words: &mut Vec<String>, word: &mut String) {
    end_word(words, word);
    if !words.is_empty() {
        commands.push(core::mem::take(words));
    }
}

/// Search a `$(...)` substitution's command for the tool it runs.
fn substitution_tool(inner: &str) -> Result<Found, Error> {
    let tool = runner_label(inner)?;
    Ok(if tool == SHELL_SECTION {
        Found::Nothing
    } else {
        Found::Tool(tool)
    })
}

/// Search one command for the tool it runs.
fn command_tool(words: &[String], assignment: &Regex, command: &Regex) -> Result<Found, Error> {
    let mut rest = words.iter();
    let mut after_xargs = false;
    while let Some(word) = rest.next() {
        if let Some(inner) = word.strip_prefix("$(").and_then(|inner| inner.strip_suffix(')')) {
            return substitution_tool(inner);
        }
        if word.starts_with("{{") {
            if !word.ends_with("}}") {
                let _closing: Option<&String> = rest.by_ref().find(|later| later.ends_with("}}"));
            }
            continue;
        }
        if assignment.is_match(word) {
            let value = word.split_once('=').map_or_default(|(_, value)| value);
            let inner = value.strip_prefix("$(").and_then(|inner| inner.strip_suffix(')'));
            if let Some(Found::Tool(tool)) = inner.map(substitution_tool).transpose()? {
                return Ok(Found::Tool(tool));
            }
            continue;
        }
        if after_xargs && word.starts_with('-') {
            continue;
        }
        let name = word.as_str();
        if name == "xargs" {
            after_xargs = true;
            continue;
        }
        // recur reruns the command after its `--`, and its options before that take values, so all are passed over.
        if name == "recur" && rest.by_ref().any(|later| later == "--") {
            continue;
        }
        if PREFIXES.contains(&name) {
            continue;
        }
        if PLUMBING.contains(&name) || matches!(name, "[" | "[[" | "test" | "for" | "case" | "eval") {
            return Ok(Found::Nothing);
        }
        if name == "cargo" {
            return Ok(Found::Tool(cargo_label(rest.as_slice())));
        }
        if name == "conda_exe" {
            let binary = rest.nth(1).map_or_else(|| "conda_exe".to_owned(), Clone::clone);
            return Ok(Found::Tool(binary));
        }
        if let Some(variable) = name.strip_prefix('$') {
            if !variable.is_empty()
                && variable
                    .chars()
                    .all(|letter| letter.is_ascii_uppercase() || letter == '_')
            {
                return Ok(Found::Tool(variable.to_ascii_lowercase()));
            }
            return Ok(Found::Nothing);
        }
        if command.is_match(name) {
            return Ok(Found::Tool(name.to_owned()));
        }
        return Ok(Found::Nothing);
    }
    Ok(Found::Nothing)
}

/// Label a `cargo` invocation by its subcommand, or by the package a `cargo run -p` runs.
///
/// A `+toolchain` selector is skipped, including one spelt as a `+{{ vars.... }}` template across several words.
fn cargo_label(args: &[String]) -> String {
    let mut in_template = false;
    let mut words = args.iter().filter(|word| {
        let skip = in_template || word.starts_with('+');
        if word.contains("{{") && !word.contains("}}") {
            in_template = true;
        } else if word.contains("}}") {
            in_template = false;
        } else {
            // A word outside any template leaves the state as it was.
        }
        !skip
    });
    let Some(subcommand) = words.next() else {
        return "cargo".to_owned();
    };
    if subcommand == "run" {
        let mut after = words.skip_while(|word| *word != "-p");
        if let Some(package) = after.nth(1).filter(|package| !package.starts_with('$')) {
            return package.clone();
        }
    }
    format!("cargo {subcommand}")
}

/// Write one section's checks, each with its envs, the aggregate that runs it, its description and its configs.
fn render_entries(out: &mut String, entries: &[Check<'_>], parents: &Parents, repairs: &Repairs) -> Result<(), Error> {
    for check in entries {
        let task = check.primary;
        let run_by = parents.get(&task.name).map_or_else(
            || "not run by `mise run check`".to_owned(),
            |names| format!("run by {}", code_list(names)),
        );
        let configs = check_paths(check, config_paths)?;
        let running: Vec<&str> = check.running.iter().map(|definition| definition.env.as_str()).collect();
        let mut text = format!("`{}` ({}", task.name, envs(&running));
        if !check.idle.is_empty() {
            write!(text, "; runs no tool in the {}", envs(&check.idle))?;
        }
        write!(text, "; {run_by})")?;
        if !task.description.is_empty() {
            write!(text, " -- {}", task.description.trim_end_matches('.'))?;
        }
        text.push('.');
        if let Some(found) = repairs.get(&task.name) {
            write!(text, " Repaired by {}.", code_list(found))?;
        }
        if !configs.is_empty() {
            write!(text, " Config: {}.", code_list(&configs))?;
        }
        out.push_str(&wrap("- ", "  ", &text));
    }
    Ok(())
}

/// The paths `found` reads from each running definition of `check`, with the configs each of its tools finds by itself.
fn check_paths(
    check: &Check<'_>,
    found: fn(&str) -> Result<BTreeSet<String>, Error>,
) -> Result<BTreeSet<String>, Error> {
    let mut paths = BTreeSet::new();
    for definition in &check.running {
        paths.extend(found(&definition.body)?);
    }
    for tool in &check.tools {
        paths.extend(implicit_configs(tool).iter().map(|path| (*path).to_owned()));
    }
    Ok(paths)
}

/// Each item in backticks, joined by commas, as an entry lists names and paths.
fn code_list<I>(items: I) -> String
where
    I: IntoIterator,
    I::Item: core::fmt::Display,
{
    items
        .into_iter()
        .map(|item| format!("`{item}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Name a list of envs as an entry does: "`default` env", or "`default`, `windows` envs".
fn envs(names: &[&str]) -> String {
    let noun = if names.len() == 1 { "env" } else { "envs" };
    format!("{} {noun}", code_list(names))
}

/// The paths a `run` body passes as a tool's configuration: those following a config-style flag.
///
/// A path handed over as an input to check rather than as configuration -- a rule directory a policy validates the
/// layout of -- follows no such flag, so it is not mistaken for the rules of the check that reads it.
pub fn rule_sources(body: &str) -> Result<BTreeSet<String>, Error> {
    let flagged = Regex::new(
        r#"(?:^|\s)(?:--config-file|--config|--policy|--schema|--rule|-c|-p)(?:\s+|=)"?[^"\s]*?(config/[\w./-]*\w)"#,
    )?;
    Ok(flagged
        .captures_iter(body)
        .filter_map(|caps| caps.get(1))
        .map(|found| found.as_str().to_owned())
        .collect())
}

/// Every rule file a section's checks read.
///
/// Those are found under the paths each running definition passes as configuration and the configs each tool those
/// definitions invoke finds by itself, plus the repo-check modules when one of the tools is that binary.
fn section_rule_files(root: &Path, entries: &[Check<'_>]) -> Result<BTreeSet<PathBuf>, Error> {
    let mut files = BTreeSet::new();
    for check in entries {
        for source in check_paths(check, rule_sources)? {
            collect_rule_files(&root.join(source), &mut files)?;
        }
    }
    if entries.iter().any(|check| check.tools.contains(REPO_CHECK)) {
        let src = root.join(REPO_CHECK_SRC);
        for module in repo_checks(&fs::read_to_string(src.join("main.rs"))?)? {
            let _new_file: bool = files.insert(src.join(format!("{module}.rs")));
        }
    }
    Ok(files)
}

/// Render one Rego policy, returning the rendering, how many rules it holds, and how many of those are meta rules.
fn policy(root: &Path, file: &Path, stem: &str) -> Result<(String, usize, usize), Error> {
    let source = fs::read_to_string(file)?;
    let summaries = rego_summaries(&relative_path(root, file), &source)?;
    let meta = rego_is_meta(&source)?;
    let meta_rules = if meta { summaries.len() } else { 0 };
    Ok((
        render_policy(stem, &file_links(root, file, stem)?, &summaries, meta),
        summaries.len(),
        meta_rules,
    ))
}

/// The rules a section's checks are configured with, and the deepest directory every rule file shares.
///
/// Rule files are recognised by format rather than by tool: a `.rego` policy (not a `_test.rego`), a `.schema.json`
/// schema, and a YAML document that is a rule (`id` + `message`), lists rules (`rules:` as a sequence), or points
/// at directories of them (`ruleDirs:`), and a TOML manifest's `[workspace.lints]` tables. A directory is searched
/// recursively. A section with none renders nothing.
fn section_rules(root: &Path, entries: &[Check<'_>]) -> Result<SectionRules, Error> {
    let files = section_rule_files(root, entries)?;
    let trees = if files.is_empty() {
        BTreeMap::new()
    } else {
        generated_trees(root)?
    };
    let mut listed = Vec::new();
    let mut policies = String::default();
    let mut policy_rules = 0_usize;
    let mut meta_policy_rules = 0_usize;
    for file in &files {
        let name = file.file_name().and_then(|found| found.to_str()).unwrap_or_default();
        if let Some(stem) = name.strip_suffix(".rego") {
            let (rendered_policy, rules, meta_rules) = policy(root, file, stem)?;
            policies.push_str(&rendered_policy);
            policy_rules = policy_rules.saturating_add(rules);
            meta_policy_rules = meta_policy_rules.saturating_add(meta_rules);
        } else if let Some(stem) = name.strip_suffix(".schema.json") {
            listed.push(schema_rule(root, file, stem, &trees)?);
        } else if has_extension(file, "toml") {
            listed.extend(lint_rules(file)?);
        } else if has_extension(file, "rs") {
            listed.push(rust_check_rule(root, file)?);
        } else {
            listed.extend(yaml_rules(root, file, &trees)?);
        }
    }
    listed.sort_by(|left, right| left.name.cmp(&right.name));
    let mut rendered = render_rules(&listed)?;
    rendered.push_str(&policies);
    let location = match files.iter().collect::<Vec<_>>().as_slice() {
        [single] => relative_path(root, single),
        _ => common_dir(root, &files),
    };
    let meta_listed = listed.iter().filter(|rule| rule.meta).count();
    Ok(SectionRules {
        location,
        rendered,
        count: listed.len().saturating_add(policy_rules),
        meta: meta_listed.saturating_add(meta_policy_rules),
    })
}

/// Add every rule file at `path` to `files`, searching a directory recursively and following `ruleDirs`.
fn collect_rule_files(path: &Path, files: &mut BTreeSet<PathBuf>) -> Result<(), Error> {
    if path.is_dir() {
        let mut children: Vec<_> = fs::read_dir(path)?
            .map(|entry| entry.map(|found| found.path()))
            .collect::<Result<_, _>>()?;
        children.sort();
        for child in children {
            collect_rule_files(&child, files)?;
        }
        return Ok(());
    }
    let name = path.file_name().and_then(|found| found.to_str()).unwrap_or_default();
    if !path.is_file() || name.ends_with("_test.rego") {
        return Ok(());
    }
    if has_extension(path, "rego") || is_schema(path) || (has_extension(path, "toml") && declares_lints(path)?) {
        let _new_file: bool = files.insert(path.to_path_buf());
        return Ok(());
    }
    if !has_extension(path, "yaml") {
        return Ok(());
    }
    for document in yaml_documents(path)? {
        let rule_dirs = document.get("ruleDirs").and_then(serde_yaml::Value::as_sequence);
        for dir in rule_dirs.into_iter().flatten().filter_map(serde_yaml::Value::as_str) {
            collect_rule_files(&path.parent().unwrap_or(path).join(dir), files)?;
        }
        let single = document.get("id").is_some() && document.get("message").is_some();
        let listed = document.get("rules").and_then(serde_yaml::Value::as_sequence).is_some();
        if single || listed {
            let _new_file: bool = files.insert(path.to_path_buf());
        }
    }
    Ok(())
}

/// The configs a tool finds by itself, or none.
fn implicit_configs(tool: &str) -> &'static [&'static str] {
    IMPLICIT_CONFIGS
        .iter()
        .find(|(known, _)| *known == tool)
        .map_or(&[], |(_, paths)| paths)
}

/// The `[workspace.lints]` tables of a TOML manifest, keyed by lint tool (`rust`, `clippy`, `rustdoc`).
fn workspace_lints(path: &Path) -> Result<toml::Table, Error> {
    let manifest: toml::Table = toml::from_str(&fs::read_to_string(path)?)?;
    let lints = manifest.get("workspace").and_then(|workspace| workspace.get("lints"));
    Ok(lints.and_then(toml::Value::as_table).cloned().unwrap_or_default())
}

/// Whether a TOML manifest configures any lints in `[workspace.lints]`.
fn declares_lints(path: &Path) -> Result<bool, Error> {
    Ok(!workspace_lints(path)?.is_empty())
}

/// A `[workspace.lints.<tool>]` entry's lint, named as a `#[expect]` would name it.
///
/// A lint of the `rust` table is the compiler's own and goes unprefixed; every other table names its tool, as in
/// `clippy::unwrap_used`.
fn lint_name(tool: &str, lint: &str) -> String {
    if tool == "rust" {
        lint.to_owned()
    } else {
        format!("{tool}::{lint}")
    }
}

/// The lint each `[workspace.lints]` entry is marked as the opposite of, keyed by the entry's `lint_name`.
///
/// Some lints, most of them in clippy's `restriction` group, come in pairs where one demands the spelling the other
/// rejects, so the workspace can deny at most one of the two. The entry that settles such a pair carries an `# Opposite
/// of <lint>.` line in the comment block directly above it, naming the other lint the same way.
#[must_use]
pub fn lint_opposites(manifest: &str) -> BTreeMap<String, String> {
    let mut opposites = Vec::new();
    let mut tool = "";
    let mut opposite = "";
    for line in manifest.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            tool = header
                .strip_prefix("workspace.lints.")
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or_default();
            opposite = "";
        } else if let Some(comment) = line.strip_prefix('#') {
            if let Some(name) = comment
                .trim()
                .strip_prefix("Opposite of ")
                .and_then(|rest| rest.strip_suffix('.'))
            {
                opposite = name;
            }
        } else if let Some((lint, _)) = line.split_once('=')
            && !tool.is_empty()
            && !opposite.is_empty()
        {
            opposites.push((lint_name(tool, lint.trim()), opposite.to_owned()));
            opposite = "";
        } else {
            opposite = "";
        }
    }
    opposites.into_iter().collect()
}

/// Every lint a manifest's `[workspace.lints]` sets, named by [`lint_name`], with its level.
///
/// The description is the level, with the priority when one is set and the lint it is the opposite of when its entry is
/// marked as one by [`lint_opposites`].
fn lint_rules(path: &Path) -> Result<Vec<Rule>, Error> {
    let rustc_levels = rustc_lint_levels()?;
    let opposites = lint_opposites(&fs::read_to_string(path)?);
    let mut rules = Vec::new();
    for (tool, lints) in workspace_lints(path)? {
        for (lint, setting) in lints.as_table().into_iter().flatten() {
            let name = lint_name(&tool, lint);
            let level = setting
                .as_str()
                .or_else(|| setting.get("level").and_then(toml::Value::as_str))
                .unwrap_or_default();
            described(path, &name, "level", level)?;
            let priority = setting.get("priority").and_then(toml::Value::as_integer);
            let mut description = priority.map_or_else(|| level.to_owned(), |rank| format!("{level}, priority {rank}"));
            if let Some(opposite) = opposites.get(&name) {
                write!(description, ", opposite of `{opposite}`")?;
            }
            let link = lint_link(&tool, lint, &rustc_levels);
            rules.push(Rule {
                name,
                description,
                link,
                files: String::default(),
                exceptions: String::default(),
                meta: false,
            });
        }
    }
    Ok(rules)
}

/// Whether `path` carries `extension`, compared case-insensitively.
fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

/// Whether `path` is a JSON schema, named `<stem>.schema.json`.
fn is_schema(path: &Path) -> bool {
    has_extension(path, "json")
        && path
            .file_stem()
            .is_some_and(|stem| has_extension(Path::new(stem), "schema"))
}

/// Every YAML document in one file.
fn yaml_documents(path: &Path) -> Result<Vec<serde_yaml::Value>, Error> {
    let source = fs::read_to_string(path)?;
    let mut documents = Vec::new();
    for document in serde_yaml::Deserializer::from_str(&source) {
        documents.push(serde_yaml::Value::deserialize(document)?);
    }
    Ok(documents)
}

/// Whether a YAML rule names the paths it is limited to, and the paths it leaves out.
///
/// One kind of rule lists them under its own `files` and `ignores`, the other under `paths.include` and
/// `paths.exclude`.
fn path_filters(rule: &serde_yaml::Value) -> (bool, Vec<String>) {
    let nested = |key: &str| rule.get("paths")?.get(key);
    let limited = rule.get("files").or_else(|| nested("include")).is_some();
    let excluded = [rule.get("ignores"), nested("exclude")]
        .into_iter()
        .flatten()
        .filter_map(serde_yaml::Value::as_sequence)
        .flatten()
        .filter_map(serde_yaml::Value::as_str)
        .map(str::to_owned)
        .collect();
    (limited, excluded)
}

/// The rules one YAML rule file defines: each document that is a rule, or each entry of a `rules:` list.
fn yaml_rules(root: &Path, path: &Path, trees: &BTreeMap<String, Vec<String>>) -> Result<Vec<Rule>, Error> {
    let mut rules = Vec::new();
    for document in yaml_documents(path)? {
        let entries = document
            .get("rules")
            .and_then(serde_yaml::Value::as_sequence)
            .map_or_else(|| vec![document.clone()], Clone::clone);
        for entry in entries.iter().filter(|entry| entry.get("id").is_some()) {
            let field = |key: &str| {
                entry
                    .get(key)
                    .and_then(serde_yaml::Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            // A rule file's own `metadata` key, not the cargo subcommand the rule exists to keep out.
            // ast-grep-ignore: no-metadata-literal
            let metadata = entry.get("metadata");
            let meta = metadata
                .and_then(|metadata| metadata.get("meta"))
                .and_then(serde_yaml::Value::as_bool)
                .unwrap_or_default();
            let (limited, excluded) = path_filters(entry);
            let rule = Rule {
                name: field("id"),
                description: field("message"),
                link: String::default(),
                files: file_links(root, path, &field("id"))?,
                exceptions: exceptions_note(&relative_path(root, path), limited, &excluded, trees),
                meta,
            };
            described(path, &rule.name, "message", &rule.description)?;
            rules.push(rule);
        }
    }
    Ok(rules)
}

/// What the `[[rule]]`s of [`SCHEMA_CONFIG`] applying the schema at `path` leave out.
///
/// It is empty for a schema none of them applies, since the task running that one picks its files.
fn schema_exceptions(root: &Path, path: &Path, trees: &BTreeMap<String, Vec<String>>) -> Result<String, Error> {
    let config: toml::Table = toml::from_str(&fs::read_to_string(root.join(SCHEMA_CONFIG))?)?;
    let schema = relative_path(root, path);
    let rules = config.get("rule").and_then(toml::Value::as_array);
    let applying: Vec<&toml::Value> = rules
        .into_iter()
        .flatten()
        .filter(|rule| {
            let applied = rule.get("schema").and_then(|applied| applied.get("path"));
            applied.and_then(toml::Value::as_str) == Some(schema.as_str())
        })
        .collect();
    if applying.is_empty() {
        return Ok(String::default());
    }
    let limited = applying.iter().all(|rule| rule.get("include").is_some());
    let excluded: Vec<String> = applying
        .iter()
        .filter_map(|rule| rule.get("exclude"))
        .flat_map(strings)
        .collect();
    Ok(exceptions_note(&schema, limited, &excluded, trees))
}

/// One schema rule: the schema's file stem, with its `title` and `description`.
fn schema_rule(root: &Path, path: &Path, stem: &str, trees: &BTreeMap<String, Vec<String>>) -> Result<Rule, Error> {
    let schema: serde_json::Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let field = |key: &str| {
        schema
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    described(path, stem, "title", &field("title"))?;
    described(path, stem, "description", &field("description"))?;
    Ok(Rule {
        name: stem.to_owned(),
        description: format!("{}: {}", field("title"), field("description")),
        link: String::default(),
        files: file_links(root, path, stem)?,
        exceptions: schema_exceptions(root, path, trees)?,
        meta: false,
    })
}

/// One policy file, followed by the summary of each of its rules; nothing for a file with no rules.
fn render_policy(stem: &str, files: &str, summaries: &[String], meta: bool) -> String {
    if summaries.is_empty() {
        return String::default();
    }
    let marker = if meta { " (meta)" } else { "" };
    let mut out = wrap("- ", "  ", &format!("`{stem}`{marker} {files}:"));
    for summary in summaries {
        out.push_str(&wrap("  - ", "    ", summary));
    }
    out
}

/// The deepest directory, relative to `root`, that contains every one of `files`.
fn common_dir(root: &Path, files: &BTreeSet<PathBuf>) -> String {
    let mut parents = files.iter().filter_map(|file| file.parent());
    let Some(first) = parents.next() else {
        return String::default();
    };
    let mut common = first.to_path_buf();
    for parent in parents {
        while !parent.starts_with(&common) {
            if !common.pop() {
                break;
            }
        }
    }
    relative_path(root, &common)
}

/// `path` relative to `root`, with `/` separators on every platform.
fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Render a rule list, one bullet per rule, its description flattened onto wrapped lines.
///
/// The rule's `files` links come before the description, and what the rule leaves out after it.
///
/// A rule with a documentation page links to it through a reference labelled by [`link_label`], its URL defined after
/// the list, so a long lint name and its URL never have to share one line.
fn render_rules(rules: &[Rule]) -> Result<String, Error> {
    let mut out = String::default();
    let mut references = String::default();
    let mut labels = BTreeSet::new();
    for rule in rules {
        let mut shown = format!("`{}`", rule.name);
        if !rule.link.is_empty() {
            let label = link_label(&rule.name, &rule.link);
            if !labels.insert(label.clone()) {
                return Err(Error::DuplicateLinkLabel(format!(
                    "`{}` would share the link label `{label}` with an earlier rule",
                    rule.name,
                )));
            }
            writeln!(references, "[{label}]: {}", rule.link)?;
            shown = format!("[{shown}][{label}]");
        }
        if rule.meta {
            shown.push_str(" (meta)");
        }
        if !rule.files.is_empty() {
            write!(shown, " {}", rule.files)?;
        }
        let description = rule.description.trim_end();
        write!(shown, " -- {description}")?;
        if !rule.exceptions.is_empty() {
            if !description.ends_with(['.', '!', '?']) {
                shown.push('.');
            }
            write!(shown, " {}", rule.exceptions)?;
        }
        out.push_str(&wrap("- ", "  ", &shown));
    }
    if !references.is_empty() {
        out.push('\n');
        out.push_str(&references);
    }
    Ok(out)
}

/// The reference label a rule's documentation link is defined under, derived from the rule's name alone.
///
/// The label is the name without its tool prefix, so adding or removing a rule never relabels any other. Where
/// `[label]: <link>` would run past `WIDTH`, whole words are dropped from the end of the name until it fits --
/// `allow_attributes_without_reason` becomes `allow_attributes_without` -- which is just as stable, and leaves only
/// real words for the spell checker to read.
#[must_use]
pub fn link_label(name: &str, link: &str) -> String {
    let bare = name.rsplit("::").next().unwrap_or(name);
    let budget = WIDTH.saturating_sub(link.len()).saturating_sub("[]: ".len());
    let mut words: Vec<&str> = bare.split('_').collect();
    while words.len() > 1 && words.join("_").len() > budget {
        let _: Option<&str> = words.pop();
    }
    words.join("_")
}

/// The documentation page for one lint of a `[workspace.lints.<tool>]` table, or empty when it has none.
///
/// A clippy lint links to its entry in the stable lint index, and a clippy group to nothing, since groups have no entry
/// there. A rustdoc lint links to its heading on the rustdoc lints page. A compiler lint's page depends on its default
/// level -- the rustc book lists allow-, warn- and deny-by-default lints on separate pages, and groups on a fourth --
/// so it is found in `rustc_levels`; a lint the installed rustc does not list stays unlinked.
fn lint_link(tool: &str, lint: &str, rustc_levels: &BTreeMap<String, String>) -> String {
    let anchor = lint.replace('_', "-");
    let rustc_page = |page: &str| format!("https://doc.rust-lang.org/rustc/lints/listing/{page}");
    match tool {
        "clippy" if !CLIPPY_GROUPS.contains(&lint) => {
            format!("https://rust-lang.github.io/rust-clippy/stable/index.html#{lint}")
        }
        "rustdoc" => format!("https://doc.rust-lang.org/rustdoc/lints.html#{lint}"),
        "rust" => match rustc_levels.get(lint).map(String::as_str) {
            Some("group") => "https://doc.rust-lang.org/rustc/lints/groups.html".to_owned(),
            Some("allow") => rustc_page(&format!("allowed-by-default.html#{anchor}")),
            Some("warn") => rustc_page(&format!("warn-by-default.html#{anchor}")),
            Some("deny" | "forbid") => rustc_page(&format!("deny-by-default.html#{anchor}")),
            Some(_) | None => String::default(),
        },
        _ => String::default(),
    }
}

/// The default level rustc gives each of its own lints, and `group` for each lint group, read from `rustc -W help`.
///
/// Names are returned in their `snake_case` spelling, as `[workspace.lints.rust]` writes them; rustc prints them
/// hyphenated.
fn rustc_lint_levels() -> Result<BTreeMap<String, String>, Error> {
    let help = std::process::Command::new("rustc")
        .args(["-W", "help"])
        .output_checked_utf8()?
        .stdout;
    let mut levels = BTreeMap::new();
    let mut in_groups = false;
    for line in help.lines() {
        if line.starts_with("Lint groups provided by rustc") {
            in_groups = true;
            continue;
        }
        let mut columns = line.split_whitespace();
        let (Some(name), Some(second)) = (columns.next(), columns.next()) else {
            continue;
        };
        if name == "name" || name.starts_with("----") {
            continue;
        }
        let level = if in_groups { "group" } else { second };
        if in_groups || matches!(level, "allow" | "warn" | "deny" | "forbid") {
            let _previous: Option<String> = levels.insert(name.replace('-', "_"), level.to_owned());
        }
    }
    Ok(levels)
}
