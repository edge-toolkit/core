//! Covers the pieces `CHECKS.md` is assembled from: tool detection, config paths, Rego summaries, meta policies,
//! wrapping, a rule's links and exceptions, and the merging of a check that several envs define.
//!
//! The `run` bodies here use made-up tool names, since what is under test is the shell parsing around them.
#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};

use et_int_gen::Error;
use et_int_gen::checks::{
    SCHEMA_CONFIG, config_paths, exceptions_note, generated_stamp, link_label, lint_opposites, pair_repairs,
    rego_is_meta, rego_summaries, render, repo_checks, rule_sources, runner_label, rust_check_summary, wrap,
};
use fs_err as fs;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

/// The default config of a repo whose checks the `mingw` and `windows` envs define again.
const DEFAULT_CONFIG: &str = r#"
[tasks.check]
depends = ["lintx-check", "plain-check", "scanz-check", "toolz-check"]

[tasks.lintx-check]
run = "lintx ."

[tasks.plain-check]
run = "git diff --exit-code"

[tasks.scanz-check]
run = "scanz ."

[tasks.toolz-check]
run = "toolz ."
"#;

/// The `windows` env's overrides: no tool, the same tool, shell like the default, and a tool with implicit configs.
const WINDOWS_CONFIG: &str = r#"
[tasks.lintx-check]
run = "true"

[tasks.plain-check]
run = "git diff --exit-code --ignore-cr-at-eol"

[tasks.scanz-check]
run = "scanz --windows ."

[tasks.toolz-check]
run = "cargo clippy"
"#;

/// The set of paths a path-collecting function is expected to return.
fn paths(expected: &[&str]) -> BTreeSet<String> {
    expected.iter().map(|path| (*path).to_owned()).collect()
}

/// Assert the tool `runner_label` names for a `run` body.
fn assert_tool(body: &str, expected: &str) {
    let label = runner_label(body).unwrap();
    assert_eq!(label, expected, "tool for body {body:?}");
}

#[test]
fn single_command_names_its_tool() {
    assert_tool("lintx scan --config config/lintx --error .", "lintx");
    assert_tool("scanz", "scanz");
}

#[test]
fn cargo_is_labelled_by_subcommand_or_package() {
    assert_tool("cargo clippy --keep-going --workspace --tests", "cargo clippy");
    assert_tool("cargo +{{ vars.rust_nightly }} fmt -- --check", "cargo fmt");
    assert_tool("cargo run -q -p et-int-repo-check", "et-int-repo-check");
    assert_tool(
        "cargo run --features markdown-help -q -p \"$crate\" -- --markdown-help",
        "cargo run",
    );
}

#[test]
fn plumbing_and_shell_syntax_are_skipped() {
    assert_tool(
        "git ls-files '*Dockerfile' | rg -v x |\n  xargs -0 lintx --config config/lintx.yaml",
        "lintx",
    );
    assert_tool("cfg=config/scanz.toml\nscanz --config \"$cfg\" '**/*.md'", "scanz");
    assert_tool(
        ": \"${TOKEN:=$(gh auth token)}\"\nexport TOKEN\ncargo udeps\n",
        "cargo udeps",
    );
    assert_tool("while read -r line; do\n  lintx \"$line\"\ndone", "lintx");
    assert_tool(
        "run() {\n  recur --attempts 4 --delay 10s --condition 'code != 2' -- lintx \"$@\"\n}\nrun .",
        "lintx",
    );
    assert_tool("# a comment naming fakecmd\nscanz check", "scanz");
}

#[test]
fn substitutions_are_searched_and_quoted_parens_do_not_close_them() {
    assert_tool(
        "rc=0\nout=\"$(cargo audit --config config/audit.toml check 2>&1)\" || rc=$?",
        "cargo audit",
    );
    assert_tool("tidy=\"$(conda_exe some-pkg tidyq)\"\n\"$tidy\" x.c", "tidyq");
    let lock_check = [
        "drift=$(git diff | rg \"^[-+](version|backend) = \" || true)\n",
        "if [ -n \"$drift\" ]; then\n",
        "  echo \"differ; commit the lockfiles\" >&2\n",
        "fi",
    ]
    .concat();
    assert_tool(&lock_check, "Shell-script checks");
}

#[test]
fn env_provided_tools_and_pure_shell_bodies() {
    assert_tool("\"$MVN\" -q compile", "mvn");
    assert_tool("git diff --exit-code -- .dockerignore", "Shell-script checks");
    assert_tool(
        "for cfg in .mise/config*.toml; do\n  echo \"$cfg\"\ndone",
        "Shell-script checks",
    );
}

#[test]
fn case_patterns_are_not_commands() {
    let arms = [
        "case \"$branch\" in\n",
        "  *reorg*)\n    echo reorg\n    exit 0\n    ;;\n",
        "  # a comment between arms\n",
        "  main | release-x)\n    echo sweep\n    exit 0\n    ;;\n",
        "esac\n",
        "scanz check",
    ]
    .concat();
    assert_tool(&arms, "scanz");
    assert_tool("case $x in a) lintx;; esac", "lintx");
    assert_tool(
        "if [ -n \"$x\" ]; then case $x in\n  main | dev) scanz;;\nesac; fi",
        "scanz",
    );
    assert_tool(
        "case $x in\n  'a)b' | c) echo;&\n  d) echo;;&\n  *) scanz;;\nesac",
        "scanz",
    );
    assert_tool("echo case x in\nscanz", "scanz");
    assert_tool("case \"$x\" in foo\\)bar | baz) echo ok ;; esac\nscanz", "scanz");
    assert_tool("case x in a) echo ok;; esac&&scanz", "scanz");
    assert_tool("( case \"$x\" in main | release) scanz ;; esac )", "scanz");
    assert_tool(
        "case \"$x\" in \\esac | main | release) echo ok ;; esac\nscanz",
        "scanz",
    );
    assert_tool("case \"$x\" in \"foo\"#bar) echo ok ;; esac\nscanz", "scanz");
    assert_tool(
        "case x in $(printf a) | main | release) echo ok ;; esac\nscanz",
        "scanz",
    );
    assert_tool("case x in \"a\\\"b\" | c) echo ok ;; esac\nscanz", "scanz");
}

#[test]
fn config_paths_finds_config_files_and_mise_helpers_only() {
    let found = config_paths(
        "--config config/audit.toml {{ config_root }}/config/scanz.toml -f .mise/fmt-mise.awk .mise/config*.toml",
    )
    .unwrap();
    assert_eq!(
        found,
        paths(&["config/audit.toml", "config/scanz.toml", ".mise/fmt-mise.awk"]),
    );
}

#[test]
fn rule_sources_takes_only_flagged_config_paths() {
    let body = [
        "lintx -c config/lintx/sgconfig.yaml\n",
        "scanz --config config/scanz\n",
        "policyq test -p config/policy $files config/inputs/rules\n",
        "schemaz lint --schema \"file:///${PWD#/}/config/schemas/one.schema.json\" Cargo.toml",
    ]
    .concat();
    let expected = [
        "config/lintx/sgconfig.yaml",
        "config/scanz",
        "config/policy",
        "config/schemas/one.schema.json",
    ];
    assert_eq!(rule_sources(&body).unwrap(), paths(&expected));
}

#[test]
fn rego_summary_is_the_last_comment_block_before_each_rule() {
    let source = [
        "# File header.\npackage demo\n\n",
        "# Helper summary.\nis_x(file) if true\n\n",
        "# First rule.\n# More.\ndeny contains msg if {\n\t# body comment\n\tmsg := \"a\"\n}\n\n",
        "# Second rule.\nallowed := {1}\n\ndeny contains msg if {\n\tmsg := \"b\"\n}\n",
    ]
    .concat();
    assert_eq!(
        rego_summaries("demo.rego", &source).unwrap(),
        ["First rule.", "Second rule."],
    );
}

#[test]
fn a_policy_is_meta_only_when_its_metadata_annotation_says_so() {
    let annotated = "# Header.\n\n# METADATA\n# custom:\n#   meta: true\npackage demo\n";
    assert!(rego_is_meta(annotated).unwrap());
    assert!(rego_is_meta(&annotated.replace("# Header.\n\n", "")).unwrap());
    assert!(rego_is_meta("# METADATA\n# custom: {meta: true}\npackage demo\n").unwrap());
    assert!(!rego_is_meta(&annotated.replace("meta: true", "meta: false")).unwrap());
    assert!(!rego_is_meta(&annotated.replace("  meta: true", "  other:\n#     meta: true")).unwrap());
    assert!(!rego_is_meta("# Header naming meta: true outside any annotation.\npackage demo\n").unwrap());
    assert!(!rego_is_meta("# METADATA\n# custom: {}\npackage demo\n# meta: true\n").unwrap());
    let rule_level = "package demo\n\n# METADATA\n# custom:\n#   meta: true\ndeny contains msg if {\n}\n";
    assert!(!rego_is_meta(rule_level).unwrap());
    assert!(rego_is_meta("# METADATA\n# custom:\n#   meta: true\n\npackage demo\n").unwrap());
    assert!(rego_is_meta("# METADATA\n# custom:\n#   meta: true\n\n# Header.\npackage demo\n").unwrap());
}

#[test]
fn a_malformed_package_annotation_is_an_error() {
    let error = rego_is_meta("# METADATA\n# custom: [\npackage demo\n").unwrap_err();
    assert!(matches!(error, Error::Yaml(_)));
}

#[test]
fn rego_rule_without_a_summary_comment_is_rejected() {
    let source = "package demo\n\n# Described.\ndeny contains msg if {\n}\n\ndeny contains msg if {\n}\n";
    let error = rego_summaries("demo.rego", source).unwrap_err().to_string();
    assert!(
        error.starts_with("demo.rego:7: rule has no summary comment"),
        "names the file and line: {error}",
    );
}

#[test]
fn repo_checks_are_the_modules_main_runs_once_each_in_call_order() {
    let main = [
        "mod error;",
        "mod unused;",
        "let a = typos_ignores::run()?;",
        "let b = commit_hashes::run(&files)?;",
        "let c = typos_ignores::run()?;",
        "unused::helper();",
    ]
    .join("\n");
    assert_eq!(repo_checks(&main).unwrap(), ["typos_ignores", "commit_hashes"]);
}

#[test]
fn a_repo_check_summary_is_the_first_module_doc_line() {
    let source = "//!  Rejects a stale entry.\n//!\n//! Elaboration.\nuse std::fs;\n";
    assert_eq!(rust_check_summary("a.rs", source).unwrap(), "Rejects a stale entry.");
}

#[test]
fn a_repo_check_without_a_module_doc_is_rejected() {
    for source in ["use std::fs;\n", "//!\nuse std::fs;\n"] {
        let error = rust_check_summary("src/a.rs", source).unwrap_err().to_string();
        assert!(
            error.starts_with("src/a.rs: check module has no summary"),
            "names the file: {error}",
        );
    }
}

#[test]
fn lint_opposite_is_read_from_the_comment_block_directly_above_its_entry() {
    let manifest = [
        "[workspace.lints.clippy]\n",
        "# Opposite of clippy::lint_b.\n# Why this side was chosen.\nlint_a = \"allow\"\n",
        "lint_c = \"allow\"\n",
        "# Opposite of clippy::lint_e.\n\nlint_d = \"allow\"\n",
        "[workspace.lints.rust]\n# Opposite of lint_g.\nlint_f = \"allow\"\n",
        "[workspace.package]\n# Opposite of clippy::lint_i.\nlint_h = \"allow\"\n",
    ]
    .concat();
    let expected = BTreeMap::from([
        ("clippy::lint_a".to_owned(), "clippy::lint_b".to_owned()),
        ("lint_f".to_owned(), "lint_g".to_owned()),
    ]);
    assert_eq!(lint_opposites(&manifest), expected);
}

#[test]
fn link_label_is_the_lint_name_without_its_tool() {
    assert_eq!(
        link_label("clippy::unwrap_used", "https://example.test/#unwrap_used"),
        "unwrap_used",
    );
    assert_eq!(
        link_label("unused_results", "https://example.test/#unused-results"),
        "unused_results",
    );
}

#[test]
fn link_label_is_shortened_when_its_definition_would_overflow_the_line() {
    let link = format!(
        "https://example.test/{}#allow_attributes_without_reason",
        "x".repeat(36),
    );
    assert_eq!(
        link_label("clippy::allow_attributes_without_reason", &link),
        "allow_attributes_without",
    );
}

#[test]
fn wrap_never_starts_a_continuation_line_with_a_block_marker() {
    let text = format!("{} + lock files", "word ".repeat(23));
    let wrapped = wrap("- ", "  ", &text);
    assert!(wrapped.lines().count() > 1, "the text must wrap: {wrapped}");
    assert!(
        wrapped.lines().skip(1).all(|line| !line.trim_start().starts_with("+ ")),
        "no line opens with `+`: {wrapped}",
    );
}

#[test]
fn wrap_keeps_a_two_word_code_span_on_one_line() {
    let text = format!("{}`two words` after", "word ".repeat(22));
    let wrapped = wrap("- ", "  ", &text);
    let last = wrapped.lines().last().unwrap();
    assert_eq!(last, "  `two words` after");
}

#[test]
fn wrap_splits_a_two_word_code_span_only_when_one_line_cannot_hold_it() {
    let longest_line = |half: usize| {
        let text = format!("word `{} {}`", "a".repeat(half), "b".repeat(58));
        wrap("- ", "  ", &text).lines().map(str::len).collect::<Vec<usize>>()
    };
    assert_eq!(longest_line(57), [6, 120]);
    assert_eq!(longest_line(58), [66, 61]);
}

#[test]
fn wrap_fills_lines_to_the_width_with_a_continuation_prefix() {
    let text = "word ".repeat(40);
    let wrapped = wrap("- ", "  ", &text);
    let lines: Vec<&str> = wrapped.lines().collect();
    assert!(lines.len() > 1, "40 words must not fit on one line");
    assert!(
        lines.iter().all(|line| line.len() <= 120),
        "every line within the width: {wrapped}",
    );
    assert!(
        lines.first().is_some_and(|line| line.starts_with("- word")),
        "first prefix applied: {wrapped}",
    );
    assert!(
        lines.iter().skip(1).all(|line| line.starts_with("  word")),
        "continuation prefix applied: {wrapped}",
    );
}

#[test]
fn repairs_pair_by_name_and_a_fmt_check_claims_its_formatter() {
    let checks = [
        "bare-check",
        "fmtq-check",
        "lintx-check",
        "toolz-check",
        "toolz-fmt-check",
    ];
    let pass_names = ["fmtq", "lintx-fix", "lintx-fmt", "toolz-fix", "toolz-fmt"];
    let names: BTreeSet<&str> = checks.iter().chain(&pass_names).copied().collect();
    let passes: BTreeSet<String> = pass_names.iter().map(|pass| (*pass).to_owned()).collect();
    let expected: BTreeMap<String, BTreeSet<String>> = [
        ("fmtq-check", vec!["fmtq"]),
        ("lintx-check", vec!["lintx-fix", "lintx-fmt"]),
        ("toolz-check", vec!["toolz-fix"]),
        ("toolz-fmt-check", vec!["toolz-fmt"]),
    ]
    .into_iter()
    .map(|(check, found)| (check.to_owned(), found.into_iter().map(str::to_owned).collect()))
    .collect();
    assert_eq!(pair_repairs(&names, &passes).unwrap(), expected);
}

#[test]
fn a_pass_no_check_pairs_with_is_named() {
    let names = BTreeSet::from(["lintx-check", "lintx-fix", "orphan-fmt", "stray-fix"]);
    let passes = BTreeSet::from(["lintx-fix".to_owned(), "orphan-fmt".to_owned(), "stray-fix".to_owned()]);
    let message = pair_repairs(&names, &passes).unwrap_err().to_string();
    let passes_named = "`fix` or `fmt` runs `orphan-fmt`, `stray-fix`";
    assert_eq!(
        message,
        format!("{passes_named}, which no check pairs with by name: add the check, or take the pass out"),
    );
}

#[test]
fn a_check_several_envs_define_is_listed_once_naming_the_envs_it_runs_no_tool_in() {
    let root = TempDir::new().unwrap();
    let mise = root.path().join(".mise");
    fs::create_dir(&mise).unwrap();
    fs::write(mise.join("config.toml"), DEFAULT_CONFIG).unwrap();
    // `config.mingw.toml` sorts before `config.toml`, so its no-tool definition is the first the check gets.
    fs::write(mise.join("config.mingw.toml"), "[tasks.lintx-check]\nrun = \"true\"\n").unwrap();
    fs::write(mise.join("config.windows.toml"), WINDOWS_CONFIG).unwrap();

    let rendered = render(root.path()).unwrap();

    let totals: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("- **"))
        .take(3)
        .collect();
    assert_eq!(
        totals,
        ["- **Checks:** 4", "- **Tools:** 3", "- **Shell-script checks:** 1"],
    );
    let entries: Vec<&str> = rendered.lines().filter(|line| line.starts_with("- `")).collect();
    assert_eq!(
        entries,
        [
            "- `lintx-check` (`default` env; runs no tool in the `mingw`, `windows` envs; run by `check`).",
            "- `scanz-check` (`default`, `windows` envs; run by `check`).",
            "- `toolz-check` (`default`, `windows` envs; run by `check`). Config: `Cargo.toml`, `config/clippy.toml`.",
            "- `plain-check` (`default`, `windows` envs; run by `check`).",
        ],
    );
}

/// The text of each rule bullet in a rendered catalogue, its wrapped lines joined.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of reading the rendering back; kept separate for readability"
)]
fn rule_entries(rendered: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    for line in rendered.lines() {
        if line.starts_with("- `") {
            entries.push(line.to_owned());
        } else if let (Some(rest), Some(entry)) = (line.strip_prefix("  "), entries.last_mut()) {
            entry.push(' ');
            entry.push_str(rest);
        } else {
            // A line outside any bullet belongs to no entry.
        }
    }
    entries.retain(|entry| entry.contains("[rule]("));
    entries
}

/// Write each `(path, contents)` under `root`, creating the directories it sits in.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of laying out a repository; kept separate for readability"
)]
fn write_files(root: &TempDir, files: &[(&str, &str)]) {
    for (path, contents) in files {
        let file = root.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }
}

#[test]
fn a_rule_entry_links_its_file_and_tests_and_says_what_it_skips() {
    let config = [
        "[tasks.lintx-check]\nrun = \"lintx --config config/lintx/rules\"\n",
        "[tasks.policyq-check]\nrun = \"policyq -p config/policy\"\n",
        "[tasks.scanz-check]\nrun = \"scanz --config config/scanz\"\n",
        "[tasks.schemaz-check]\nrun = \"schemaz --schema config/schemas/keys.schema.json ",
        "--schema config/schemas/loose.schema.json\"\n",
    ]
    .concat();
    let listed = [
        "rules:\n",
        "  - id: bare\n    message: Bare\n",
        "  - id: naming\n    message: Naming.\n    paths:\n      include: [/src/**]\n",
        "  - id: skipping\n    message: Skipping.\n    paths:\n      exclude: [/out/**, /a.rs]\n",
    ]
    .concat();
    let root = TempDir::new().unwrap();
    let files = [
        (".mise/config.toml", config.as_str()),
        (
            "config/generated-trees.toml",
            "[tree.out]\n[tree.made]\nrequired_in = [\"config/scanz/three.yaml\"]\n",
        ),
        (
            "config/lintx/rules/one.yaml",
            "id: one\nmessage: One.\nfiles: [\"**/*.rs\"]\nignores: [out/**]\n",
        ),
        ("config/lintx/tests/one.yaml", "id: one\n"),
        ("config/policy/two.rego", "package two\n\n# Two.\ndeny contains 1\n"),
        ("config/policy/two_test.rego", "package two_test\n"),
        ("config/scanz/three.yaml", listed.as_str()),
        ("config/scanz-tests/three.rs.yaml", "code: x\n"),
        ("config/scanz-tests/threefold.rs.yaml", "code: x\n"),
        (
            "config/schemas/keys.schema.json",
            r#"{"title": "Keys", "description": "Known ones."}"#,
        ),
        (
            "config/schemas/loose.schema.json",
            r#"{"title": "Loose", "description": "Named by no rule."}"#,
        ),
        (
            SCHEMA_CONFIG,
            "[[rule]]\nexclude = [\"b.toml\"]\nschema = { path = \"config/schemas/keys.schema.json\" }\n",
        ),
    ];
    write_files(&root, &files);

    let rendered = render(root.path()).unwrap();

    let tested = "[rule](config/scanz/three.yaml), [tests](config/scanz-tests/three.rs.yaml)";
    assert_eq!(
        rule_entries(&rendered),
        [
            concat!(
                "- `one` ([rule](config/lintx/rules/one.yaml), [tests](config/lintx/tests/one.yaml)) -- One. ",
                "Checks only the paths it names, skipping generated files only.",
            )
            .to_owned(),
            concat!(
                "- `two` ([rule](config/policy/two.rego), [tests](config/policy/two_test.rego)):",
                " - Two.",
            )
            .to_owned(),
            format!("- `bare` ({tested}) -- Bare. Skips no files."),
            format!("- `naming` ({tested}) -- Naming. Checks only the paths it names."),
            format!("- `skipping` ({tested}) -- Skipping. Skips some generated files and other files."),
            "- `keys` ([rule](config/schemas/keys.schema.json)) -- Keys: Known ones. Skips some files.".to_owned(),
            "- `loose` ([rule](config/schemas/loose.schema.json)) -- Loose: Named by no rule.".to_owned(),
        ],
    );
}

#[test]
fn an_exceptions_note_tells_a_whole_generated_tree_from_part_of_one() {
    let trees = BTreeMap::from([("out".to_owned(), Vec::new())]);
    let note = |excluded: &[&str]| {
        let excluded: Vec<String> = excluded.iter().map(|path| (*path).to_owned()).collect();
        exceptions_note("a.yaml", false, &excluded, &trees)
    };
    assert_eq!(note(&[]), "Skips no files.");
    assert_eq!(note(&["/out"]), "Skips generated files only.");
    assert_eq!(note(&["out/a/**"]), "Skips some generated files only.");
    assert_eq!(
        note(&["out/a.rs", "b.rs"]),
        "Skips some generated files and other files.",
    );
    assert_eq!(note(&["out/a.rs", "out/**"]), "Skips generated files only.");
    assert_eq!(note(&["outer/**"]), "Skips some files.");
}

#[test]
fn an_exceptions_note_counts_only_the_trees_a_config_is_required_to_skip() {
    let trees = BTreeMap::from([
        ("made".to_owned(), vec!["both.yaml".to_owned()]),
        ("out".to_owned(), vec!["both.yaml".to_owned(), "one.yaml".to_owned()]),
    ]);
    let note = |config: &str, excluded: &[&str]| {
        let excluded: Vec<String> = excluded.iter().map(|path| (*path).to_owned()).collect();
        exceptions_note(config, false, &excluded, &trees)
    };
    assert_eq!(note("one.yaml", &["out/**"]), "Skips generated files only.");
    assert_eq!(note("both.yaml", &["out/**"]), "Skips some generated files only.");
    assert_eq!(note("both.yaml", &["made/**", "out/**"]), "Skips generated files only.");
}

#[test]
fn generated_stamp_writes_a_zero_padded_iso_date() {
    let date = jiff::civil::date(2026, 3, 7);
    assert_eq!(
        generated_stamp(date),
        "Generated by the in-repo `et-int-gen` tool on 2026-03-07.",
    );
}
