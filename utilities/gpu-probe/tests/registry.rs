//! Covers adding submissions to a registry file: new entries, new sightings of known ones, repeats, and every way a
//! submission or the file it is added to is refused.
#![cfg(test)]

use std::path::PathBuf;

use et_gpu_probe_server::registry::{Outcome, RegisterError, Registry, Submission};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A file of entries with one signature and one withheld interface, laid out as the repository registry's files are.
const REGISTRY: &str = r#"# The header, kept as it is.
probe_set: 1
signatures:
  - interface: webgpu-split
    label: "Known GPU"
    seen:
      - browser: chrome
        os: macos
        cpu_arch: aarch64
        gpu: apple
        backend: metal
        window: normal
    results:
      multiply_add: "33800000"
      fma: "33800000"
  - interface: webgpu
    label: "Tor Browser"
    seen:
      - browser: tor-browser
        os: macos
        cpu_arch: aarch64
        gpu: apple
        backend: unknown
        window: normal
    blocked: true
    reason: "WebGPU is unavailable"
"#;

/// A registry file holding `text`, in a directory removed when the returned guard drops.
fn registry(text: &str) -> (TempDir, Registry) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signatures.yaml");
    fs_err::write(&path, text).unwrap();
    (dir, Registry::new(path))
}

/// A row of where a submission was seen.
fn row(browser: &str) -> Value {
    json!({
        "browser": browser,
        "browser_version": "157",
        "os": "linux",
        "cpu_arch": "x86_64",
        "gpu": "intel",
        "backend": "vulkan",
        "window": "normal",
    })
}

/// The submission `value` reads as.
fn submission(value: Value) -> Submission {
    serde_json::from_value(value).unwrap()
}

/// A signature submission through `interface`, with the results the JSON object `results` holds, seen in `browser`.
///
/// It is read from JSON text, as the server reads a request, since a `json!` value sorts its keys and so would lose the
/// order the results were given in, and any name given twice.
fn signature(interface: &str, results: &str, browser: &str) -> Submission {
    let seen = row(browser);
    let text = format!(r#"{{"interface": "{interface}", "label": "New GPU", "results": {results}, "seen": {seen}}}"#);
    serde_json::from_str(&text).unwrap()
}

/// The registry file's text.
fn text(registry: &Registry) -> String {
    fs_err::read_to_string(registry.path()).unwrap()
}

/// What adding `submission` to [`REGISTRY`] fails with, as the error words it.
fn refusal(submission: &Submission) -> RegisterError {
    let (_dir, registry) = registry(REGISTRY);
    registry.register(submission).unwrap_err()
}

#[test]
fn a_new_signature_is_appended_with_its_results_in_the_order_given() {
    let (_dir, registry) = registry(REGISTRY);
    let outcome = registry.register(&signature("webgpu-clear", r#"{"zeta": "1", "alpha": "2"}"#, "firefox"));
    assert_eq!(outcome.unwrap(), Outcome::Added(3));
    let expected = concat!(
        "  - interface: webgpu-clear\n",
        "    label: \"New GPU\"\n",
        "    seen:\n",
        "      - browser: firefox\n",
        "        browser_version: \"157\"\n",
        "        os: linux\n",
        "        cpu_arch: x86_64\n",
        "        gpu: intel\n",
        "        backend: vulkan\n",
        "        window: normal\n",
        "    results:\n",
        "      zeta: \"1\"\n",
        "      alpha: \"2\"\n",
    );
    assert_eq!(text(&registry), [REGISTRY, expected].concat());
}

#[test]
fn a_known_signature_seen_somewhere_new_gains_a_row_before_its_results() {
    let (_dir, registry) = registry(REGISTRY);
    let results = r#"{"fma": "33800000", "multiply_add": "33800000"}"#;
    let outcome = registry.register(&signature("webgpu-split", results, "firefox"));
    assert_eq!(outcome.unwrap(), Outcome::Sighted("Known GPU".to_owned()));
    let updated = text(&registry);
    let row = updated.find("      - browser: firefox\n").unwrap();
    let results = updated.find("    results:\n").unwrap();
    let blocked = updated.find("  - interface: webgpu\n").unwrap();
    assert!(row < results && results < blocked);
    assert!(updated.starts_with("# The header, kept as it is.\n"));
}

/// The known `webgpu-split` signature of [`REGISTRY`], seen at its entry's row with `extra` fields added.
fn known_seen_with(extra: &[(&str, &str)]) -> Submission {
    answering(
        "webgpu-split",
        &[("multiply_add", "33800000"), ("fma", "33800000")],
        extra,
    )
}

/// A signature through `interface` giving `results`, seen at the row of [`REGISTRY`]'s known one with `extra` added.
fn answering(interface: &str, results: &[(&str, &str)], extra: &[(&str, &str)]) -> Submission {
    let seen = [
        ("browser", "chrome"),
        ("os", "macos"),
        ("cpu_arch", "aarch64"),
        ("gpu", "apple"),
        ("backend", "metal"),
        ("window", "normal"),
    ];
    let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    };
    let row = owned(&seen).into_iter().chain(owned(extra)).collect();
    Submission::signature(interface, "ignored", owned(results), row)
}

#[test]
fn a_row_the_registry_holds_with_more_fields_already_records_a_sighting() {
    let (_dir, registry) = registry(REGISTRY);
    // Fields the registry's row does not give make a sighting of its own.
    let richer = known_seen_with(&[("device", "a laptop"), ("browser_version", "157")]);
    assert_eq!(
        registry.register(&richer).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    let after = text(&registry);
    assert!(after.contains("        device: \"a laptop\"\n"));

    // A submission giving only some of that row's fields, all the same, is already on record.
    let partial = known_seen_with(&[("device", "a laptop")]);
    assert_eq!(
        registry.register(&partial).unwrap(),
        Outcome::Present("Known GPU".to_owned()),
    );
    assert_eq!(text(&registry), after);
}

#[test]
fn a_later_day_or_run_is_the_sighting_already_on_record() {
    let (_dir, registry) = registry(REGISTRY);
    let seen_on =
        |date: &str, source: &str| known_seen_with(&[("device", "a laptop"), ("date", date), ("source", source)]);
    assert_eq!(
        registry
            .register(&seen_on("2026-11-12", "https://example.test/runs/1"))
            .unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    let recorded = text(&registry);
    for (date, source) in [
        ("2026-11-24", "https://example.test/runs/1"),
        ("2026-11-12", "https://example.test/runs/2"),
    ] {
        assert_eq!(
            registry.register(&seen_on(date, source)).unwrap(),
            Outcome::Present("Known GPU".to_owned()),
        );
    }
    assert_eq!(text(&registry), recorded);
    // Any other field still tells one sighting from another.
    let elsewhere = known_seen_with(&[("device", "a desktop"), ("date", "2026-11-24")]);
    assert_eq!(
        registry.register(&elsewhere).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
}

#[test]
fn a_browser_version_is_matched_by_its_major_version() {
    let (_dir, registry) = registry(REGISTRY);
    let at_version = |version: &str| known_seen_with(&[("browser_version", version)]);
    assert_eq!(
        registry.register(&at_version("157.0.8103.79")).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    let recorded = text(&registry);
    // A point release of the same major version is the sighting on record already, whichever way it is written.
    for point in ["157.0.8103.80", "157", "157.1"] {
        assert_eq!(
            registry.register(&at_version(point)).unwrap(),
            Outcome::Present("Known GPU".to_owned()),
        );
    }
    assert_eq!(text(&registry), recorded);
}

/// The known `webgpu-split` signature of [`REGISTRY`] seen from Chrome `version`, beside `extra` fields.
fn known_at(version: &str, extra: &[(&str, &str)]) -> Submission {
    let mut fields = vec![("browser_version", version)];
    fields.extend_from_slice(extra);
    known_seen_with(&fields)
}

#[test]
fn another_major_version_answering_the_same_widens_the_row_to_a_range() {
    let (_dir, registry) = registry(REGISTRY);
    let laptop = [("device", "a laptop")];
    assert_eq!(
        registry.register(&known_at("157.0.8103.79", &laptop)).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    let rows = text(&registry).matches("      - ").count();
    assert_eq!(
        registry.register(&known_at("159.0.1", &laptop)).unwrap(),
        Outcome::Widened("Known GPU".to_owned(), "157.0.8103.79 to 159.0.1".to_owned()),
    );
    let widened = text(&registry);
    assert!(widened.contains("        browser_version: \"157.0.8103.79 to 159.0.1\"\n        os: macos\n"));
    assert_eq!(widened.matches("      - ").count(), rows);
    // Every major version inside the range is on record, and one before it widens the range back.
    assert_eq!(
        registry.register(&known_at("158.0.2", &laptop)).unwrap(),
        Outcome::Present("Known GPU".to_owned()),
    );
    assert_eq!(
        registry.register(&known_at("155.0.1", &laptop)).unwrap(),
        Outcome::Widened("Known GPU".to_owned(), "155.0.1 to 159.0.1".to_owned()),
    );
    // A sighting differing in more than the version is one of its own.
    assert_eq!(
        registry
            .register(&known_at("160.0.1", &[("device", "a desktop")]))
            .unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
}

#[test]
fn versions_written_differently_are_not_made_into_a_range() {
    let (_dir, registry) = registry(REGISTRY);
    for version in ["157.0.1", "Claude 6.2 (Chromium 158.0.1)", "unknown"] {
        assert_eq!(
            registry.register(&known_at(version, &[])).unwrap(),
            Outcome::Sighted("Known GPU".to_owned()),
        );
    }
}

#[test]
fn a_range_is_not_widened_across_a_release_another_entry_records_answering_otherwise() {
    let otherwise = concat!(
        "  - interface: webgpu-split\n",
        "    label: \"Otherwise\"\n",
        "    seen:\n",
        "      - browser: chrome\n",
        "        browser_version: \"158.0.1\"\n",
        "        os: macos\n",
        "        cpu_arch: aarch64\n",
        "        gpu: apple\n",
        "        backend: metal\n",
        "        window: normal\n",
        "    results:\n",
        "      multiply_add: \"0\"\n",
    );
    let (_dir, registry) = registry(&[REGISTRY, otherwise].concat());
    assert_eq!(
        registry.register(&known_at("157.0.1", &[])).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    assert_eq!(
        registry.register(&known_at("159.0.1", &[])).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
}

#[test]
fn a_release_has_one_answer_whichever_order_its_sightings_are_filed_in() {
    let otherwise = || {
        answering(
            "webgpu-split",
            &[("multiply_add", "0")],
            &[("browser_version", "158.0.1")],
        )
    };
    let (_dir, first) = registry(REGISTRY);
    let (_other_dir, second) = registry(REGISTRY);
    for registered in [known_at("157.0.1", &[]), known_at("159.0.1", &[]), otherwise()] {
        let _outcome = first.register(&registered).unwrap();
    }
    for registered in [known_at("157.0.1", &[]), otherwise(), known_at("159.0.1", &[])] {
        let _outcome = second.register(&registered).unwrap();
    }
    // The range made before the other answer was filed is split back into its two ends.
    let filed = text(&first);
    assert!(!filed.contains(" to "));
    assert!(filed.contains("        browser_version: \"157.0.1\"\n"));
    assert!(filed.contains("        browser_version: \"159.0.1\"\n"));
    assert_eq!(filed, text(&second));
}

#[test]
fn a_range_taking_in_a_release_another_entry_answers_otherwise_is_refused() {
    for held in ["157.0.8103.78 to 159.0.8127.36", "158.0.1"] {
        let otherwise = answering("webgpu-split", &[("multiply_add", "0")], &[("browser_version", held)]);
        let (_dir, registry) = registry(REGISTRY);
        assert_eq!(registry.register(&otherwise).unwrap(), Outcome::Added(3));
        let before = text(&registry);
        let refused = registry.register(&known_at("158.0.1 to 160.0.1", &[])).unwrap_err();
        assert!(matches!(&refused, RegisterError::Contradicted(range) if range == "158.0.1 to 160.0.1"));
        assert!(refused.is_rejection());
        assert_eq!(text(&registry), before);
        assert_eq!(
            registry.register(&known_at("160.0.1 to 161.0.1", &[])).unwrap(),
            Outcome::Sighted("Known GPU".to_owned()),
        );
    }
}

#[test]
fn a_range_is_not_widened_across_a_release_a_row_naming_more_records_answering_otherwise() {
    let laptop = [("browser_version", "158.0.1"), ("device", "a laptop")];
    let (_dir, registry) = registry(REGISTRY);
    assert_eq!(
        registry
            .register(&answering("webgpu-split", &[("multiply_add", "0")], &laptop))
            .unwrap(),
        Outcome::Added(3),
    );
    for version in ["157.0.1", "159.0.1"] {
        assert_eq!(
            registry.register(&known_at(version, &[])).unwrap(),
            Outcome::Sighted("Known GPU".to_owned()),
        );
    }
}

#[test]
fn an_answer_through_another_interface_does_not_stop_a_range() {
    let (_dir, registry) = registry(REGISTRY);
    let elsewhere = answering(
        "webgpu-clear",
        &[("multiply_add", "0")],
        &[("browser_version", "158.0.1")],
    );
    assert_eq!(registry.register(&elsewhere).unwrap(), Outcome::Added(3));
    assert_eq!(
        registry.register(&known_at("157.0.1", &[])).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    assert_eq!(
        registry.register(&known_at("159.0.1", &[])).unwrap(),
        Outcome::Widened("Known GPU".to_owned(), "157.0.1 to 159.0.1".to_owned()),
    );
}

/// The rows of one entry, a sighting from Chrome at each of `versions` that are otherwise the same.
fn chrome_rows(versions: &[&str]) -> String {
    let rest = concat!(
        "        os: macos\n        cpu_arch: aarch64\n",
        "        gpu: apple\n        backend: metal\n        window: normal\n",
    );
    versions.iter().fold(String::default(), |rows, version| {
        [
            &rows,
            "      - browser: chrome\n        browser_version: \"",
            version,
            "\"\n",
            rest,
        ]
        .concat()
    })
}

/// A registry of [`REGISTRY`] with its known signature seen at `rows` instead, compacted, and what compacting made.
fn compacting(rows: &[String]) -> (tempfile::TempDir, Registry, Vec<Outcome>) {
    let (dir, registry) = registry(&known_rows(&rows.concat(), ""));
    let outcomes = registry.compact().unwrap();
    (dir, registry, outcomes)
}

/// [`REGISTRY`] with its known signature seen at `rows` instead, and `more` after it.
fn known_rows(rows: &str, more: &str) -> String {
    let start = REGISTRY.find("      - browser: chrome\n").unwrap();
    let end = REGISTRY.find("    results:\n").unwrap();
    [REGISTRY.get(..start).unwrap(), rows, REGISTRY.get(end..).unwrap(), more].concat()
}

#[test]
fn compacting_merges_rows_differing_only_in_the_browser_release_into_ranges() {
    let rows = [
        chrome_rows(&["159.0.1", "Claude 6.2 (Chromium 156.0.1)", "157.0.1"]),
        chrome_rows(&["158.0.1"]),
    ];
    let (_dir, registry, outcomes) = compacting(&rows);
    assert_eq!(
        outcomes,
        [
            Outcome::Widened("Known GPU".to_owned(), "157.0.1 to 159.0.1".to_owned()),
            // The 158 row is one the widened row then records, so it is dropped rather than widened into it.
            Outcome::Deduplicated("Known GPU".to_owned()),
        ],
    );
    let compacted = text(&registry);
    assert_eq!(compacted.matches("      - browser: chrome\n").count(), 2);
    assert!(compacted.contains("        browser_version: \"157.0.1 to 159.0.1\"\n"));
    assert!(compacted.contains("        browser_version: \"Claude 6.2 (Chromium 156.0.1)\"\n"));
    assert!(compacted.starts_with("# The header, kept as it is.\n"));
    assert_eq!(registry.compact().unwrap(), []);
    assert_eq!(text(&registry), compacted);
}

/// A withheld `webgpu` entry labelled `label`, giving `reason`, seen in `browser` on macOS.
fn withheld_entry(label: &str, reason: &str, browser: &str) -> String {
    format!(
        concat!(
            "  - interface: webgpu\n    label: \"{}\"\n    seen:\n      - browser: {}\n        os: macos\n",
            "        cpu_arch: aarch64\n        gpu: apple\n        backend: unknown\n        window: normal\n",
            "    blocked: true\n    reason: \"{}\"\n",
        ),
        label, browser, reason,
    )
}

#[test]
fn compacting_merges_entries_withholding_an_interface_for_the_same_reason() {
    let long = ["LibreWolf on macOS, ", &"an Apple M5 Pro MacBook Pro ".repeat(4)].concat();
    let note = "  # Firefox keeps WebGPU behind a preference.\n";
    let entries = [
        withheld_entry(long.trim_end(), "WebGPU is unavailable", "librewolf"),
        note.to_owned(),
        withheld_entry("Firefox on macOS", "WebGPU is disabled", "firefox"),
    ];
    let (_dir, registry) = registry(&[REGISTRY, &entries.concat()].concat());
    let merged = "webgpu withheld by librewolf and tor-browser on macos";
    assert_eq!(registry.compact().unwrap(), [Outcome::Merged(merged.to_owned())]);
    let compacted = text(&registry);
    assert_eq!(compacted.matches("  - interface: webgpu\n").count(), 2);
    assert!(compacted.contains(&format!(
        "    label: \"{merged}\"\n    seen:\n      - browser: tor-browser\n"
    )));
    assert!(compacted.contains("      - browser: librewolf\n"));
    assert!(compacted.contains("    reason: \"WebGPU is disabled\"\n"));
    assert!(!compacted.contains("LibreWolf on macOS"));
    assert!(compacted.contains(&format!(
        "{note}  - interface: webgpu\n    label: \"Firefox on macOS\"\n"
    )));
    assert_eq!(registry.compact().unwrap(), []);
}

#[test]
fn compacting_drops_a_row_another_row_of_its_entry_records() {
    let laptop = chrome_rows(&["157.0.1"]).replace("        window:", "        device: \"a laptop\"\n        window:");
    let rows = [chrome_rows(&["157.0.1"]), laptop, chrome_rows(&["157.0.1"])];
    let (_dir, registry, outcomes) = compacting(&rows);
    // Both the bare row and its repeat are recorded by the one naming the device.
    let dropped = Outcome::Deduplicated("Known GPU".to_owned());
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(|outcome| *outcome == dropped));
    let compacted = text(&registry);
    assert_eq!(compacted.matches("      - browser: chrome\n").count(), 1);
    assert!(compacted.contains("        device: \"a laptop\"\n"));
}

#[test]
fn compacting_leaves_apart_rows_another_entry_records_a_release_between() {
    let otherwise = [
        "  - interface: webgpu-split\n    label: \"Otherwise\"\n    seen:\n",
        &chrome_rows(&["158.0.1"]),
    ];
    let between = [
        otherwise.concat(),
        "    results:\n      multiply_add: \"0\"\n".to_owned(),
    ]
    .concat();
    let (_dir, registry) = registry(&known_rows(&chrome_rows(&["157.0.1", "159.0.1"]), &between));
    assert_eq!(registry.compact().unwrap(), []);
}

#[test]
fn compacting_a_file_not_yet_made_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::new(dir.path().join("absent.yaml"));
    assert_eq!(registry.compact().unwrap(), []);
    assert!(!registry.path().exists());
}

#[test]
fn a_long_range_is_folded_within_the_line_width_and_widened_again() {
    let (_dir, registry) = registry(REGISTRY);
    let version = |major: u32| format!("An Embedding Browser 5.11492.0.{major} (Chromium {major}.0.8078.75)");
    for major in [155, 157] {
        let _outcome = registry.register(&known_at(&version(major), &[])).unwrap();
    }
    // The range is too long for one line, so it carries on onto lines deeper than the row's fields.
    let carried = |text: &str| text.lines().filter(|line| line.starts_with("          ")).count();
    assert!(carried(&text(&registry)) > 0);
    assert_eq!(
        registry.register(&known_at(&version(158), &[])).unwrap(),
        Outcome::Widened("Known GPU".to_owned(), format!("{} to {}", version(155), version(158))),
    );
    let widened = text(&registry);
    assert!(widened.lines().all(|line| line.len() <= 120));
    assert!(!widened.contains(&version(157)));
}

#[test]
fn a_row_laid_out_where_its_version_cannot_be_rewritten_gains_a_row_beside_it() {
    let flow = concat!(
        "signatures:\n",
        "  - interface: webgpu-split\n",
        "    label: \"Known GPU\"\n",
        "    seen:\n",
        "      - {browser: chrome, browser_version: \"157.0.1\", os: macos, cpu_arch: aarch64,\n",
        "        gpu: apple, backend: metal, window: normal}\n",
        "    results:\n",
        "      multiply_add: \"33800000\"\n",
        "      fma: \"33800000\"\n",
    );
    let (_dir, registry) = registry(flow);
    assert_eq!(
        registry.register(&known_at("158.0.1", &[])).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
}

/// A file holding one `canvas-browserleaks` entry giving `results`, seen in Firefox.
fn browserleaks_registry(results: &str) -> String {
    let row = "      - browser: firefox\n        os: macos\n        cpu_arch: aarch64\n        gpu: unknown\n";
    let rest = "        backend: unknown\n        window: normal\n";
    let entry = [
        "  - interface: canvas-browserleaks\n    label: \"Firefox\"\n    seen:\n",
        row,
        rest,
    ]
    .concat();
    ["signatures:\n", &entry, "    results:\n", results].concat()
}

/// A `canvas-browserleaks` signature giving the PNG hash `md5` of the pixels `pixels`, seen in `browser`.
fn drawn(md5: &str, pixels: &str, browser: &str) -> Submission {
    let results = vec![
        ("md5".to_owned(), md5.to_owned()),
        ("pixels".to_owned(), pixels.to_owned()),
    ];
    let seen = [
        ("browser", browser),
        ("os", "macos"),
        ("cpu_arch", "aarch64"),
        ("gpu", "unknown"),
        ("backend", "unknown"),
        ("window", "normal"),
    ]
    .iter()
    .map(|(field, value)| ((*field).to_owned(), (*value).to_owned()))
    .collect();
    Submission::signature("canvas-browserleaks", "New", results, seen)
}

#[test]
fn the_same_pixels_encoded_otherwise_by_the_same_browser_are_one_answer() {
    let (_dir, registry) = registry(&browserleaks_registry("      md5: \"aa\"\n      pixels: \"p1\"\n"));
    assert_eq!(
        registry.register(&drawn("bb", "p1", "firefox")).unwrap(),
        Outcome::Present("Firefox".to_owned()),
    );
    // Another browser encoding the same pixels otherwise, or the same browser drawing others, is another answer.
    assert_eq!(
        registry.register(&drawn("bb", "p1", "chrome")).unwrap(),
        Outcome::Added(2),
    );
    assert_eq!(
        registry.register(&drawn("cc", "p2", "firefox")).unwrap(),
        Outcome::Added(3),
    );
}

#[test]
fn an_entry_recording_no_pixels_matches_its_encoding_alone() {
    let (_dir, registry) = registry(&browserleaks_registry("      md5: \"aa\"\n"));
    assert_eq!(
        registry.register(&drawn("aa", "p1", "chrome")).unwrap(),
        Outcome::Sighted("Firefox".to_owned()),
    );
    assert_eq!(
        registry.register(&drawn("bb", "p1", "firefox")).unwrap(),
        Outcome::Added(2),
    );
}

#[test]
fn an_entry_already_recording_the_sighting_is_taken_before_an_earlier_one_holding_it() {
    let chrome = browserleaks_registry("      md5: \"aa\"\n")
        .replace("browser: firefox", "browser: chrome")
        .replace("\"Firefox\"", "\"Chrome\"");
    let firefox = browserleaks_registry("      md5: \"aa\"\n      pixels: \"p1\"\n").replace("signatures:\n", "");
    let (_dir, registry) = registry(&[chrome, firefox].concat());
    let before = text(&registry);
    assert_eq!(
        registry.register(&drawn("aa", "p1", "firefox")).unwrap(),
        Outcome::Present("Firefox".to_owned()),
    );
    assert_eq!(text(&registry), before);
}

#[test]
fn results_named_as_the_canvas_ones_through_another_interface_are_not_one_drawing() {
    let canvas = browserleaks_registry("      md5: \"aa\"\n      pixels: \"p1\"\n");
    let (_dir, registry) = registry(&canvas.replace("interface: canvas-browserleaks", "interface: webgpu-split"));
    let drawing = drawn("bb", "p1", "firefox");
    let elsewhere = Submission::signature(
        "webgpu-split",
        "New",
        drawing.results.pairs().to_vec(),
        drawing.seen.clone(),
    );
    assert_eq!(registry.register(&elsewhere).unwrap(), Outcome::Added(2));
}

#[test]
fn a_repeat_of_a_known_row_changes_nothing() {
    let (_dir, registry) = registry(REGISTRY);
    let first = signature(
        "webgpu-split",
        r#"{"multiply_add": "33800000", "fma": "33800000"}"#,
        "firefox",
    );
    assert_eq!(
        registry.register(&first).unwrap(),
        Outcome::Sighted("Known GPU".to_owned()),
    );
    let after_first = text(&registry);
    assert_eq!(
        registry.register(&first).unwrap(),
        Outcome::Present("Known GPU".to_owned()),
    );
    assert_eq!(text(&registry), after_first);
}

#[test]
fn a_known_withheld_interface_seen_somewhere_new_gains_a_row_before_blocked() {
    let (_dir, registry) = registry(REGISTRY);
    // Matched by its reason, whatever the submission's label says of where it was seen.
    let blocked = submission(json!({
        "interface": "webgpu", "label": "Firefox on Linux", "blocked": true, "reason": "WebGPU is unavailable",
        "seen": row("firefox"),
    }));
    assert_eq!(
        registry.register(&blocked).unwrap(),
        Outcome::Sighted("Tor Browser".to_owned()),
    );
    let updated = text(&registry);
    assert!(updated.find("      - browser: firefox\n").unwrap() < updated.find("    blocked: true\n").unwrap());
    // Another reason is another answer, so another entry.
    let otherwise = submission(json!({
        "interface": "webgpu", "label": "Tor Browser", "blocked": true, "reason": "absent", "seen": row("firefox"),
    }));
    assert_eq!(registry.register(&otherwise).unwrap(), Outcome::Added(3));
}

#[test]
fn a_new_withheld_interface_is_appended_with_its_reason() {
    let (_dir, registry) = registry(REGISTRY.trim_end());
    let blocked = submission(json!({
        "interface": "webgl2", "label": "Say \"no\"", "blocked": true, "reason": "a \\ b", "seen": row("firefox"),
    }));
    assert_eq!(registry.register(&blocked).unwrap(), Outcome::Added(3));
    let updated = text(&registry);
    assert!(updated.contains("  reason: \"WebGPU is unavailable\"\n  - interface: webgl2\n"));
    assert!(updated.contains("    label: \"Say \\\"no\\\"\"\n"));
    assert!(updated.ends_with("    blocked: true\n    reason: \"a \\\\ b\"\n"));
}

#[test]
fn each_outcome_says_what_became_of_the_submission() {
    assert_eq!(Outcome::Added(3).to_string(), "added as entry 3 of its interface");
    assert_eq!(Outcome::Sighted("G".to_owned()).to_string(), "added a sighting to: G");
    assert_eq!(Outcome::Present("G".to_owned()).to_string(), "already present: G");
    assert_eq!(
        Outcome::Widened("G".to_owned(), "1 to 2".to_owned()).to_string(),
        "widened a sighting to browser versions 1 to 2 of: G",
    );
    assert_eq!(
        Outcome::Merged("G".to_owned()).to_string(),
        "merged an entry withheld for the same reason into: G",
    );
    assert_eq!(
        Outcome::Deduplicated("G".to_owned()).to_string(),
        "dropped a row another row records from: G",
    );
}

#[test]
fn a_submission_with_a_bad_interface_or_label_is_refused() {
    let bad_interface = signature("9webgpu", r#"{"a": "1"}"#, "firefox");
    assert!(matches!(refusal(&bad_interface), RegisterError::Interface));
    let long = signature(&"w".repeat(65), r#"{"a": "1"}"#, "firefox");
    assert!(matches!(refusal(&long), RegisterError::Interface));
    let unlabelled = submission(json!({"interface": "webgpu", "label": "", "results": {"a": "1"}, "seen": row("x")}));
    assert!(matches!(refusal(&unlabelled), RegisterError::Text(field) if field == "label"));
}

#[test]
fn a_signature_with_missing_or_unplain_results_is_refused() {
    for results in [
        "{}",
        r#"{"a": "has space"}"#,
        r#"{"a": ""}"#,
        r#"{"_a": "1"}"#,
        r#"{"a": "1", "a": "2"}"#,
    ] {
        let refused = refusal(&signature("webgpu", results, "firefox"));
        assert!(matches!(refused, RegisterError::Results));
        assert!(refused.is_rejection());
    }
    let many: Vec<String> = (0_u32..257).map(|index| format!(r#""r{index}": "1""#)).collect();
    let refused = refusal(&signature("webgpu", &format!("{{{}}}", many.join(", ")), "firefox"));
    assert!(matches!(refused, RegisterError::Results));
}

#[test]
fn a_withheld_interface_takes_a_reason_and_a_signature_none() {
    let with_results = submission(json!({
        "interface": "webgpu", "label": "L", "blocked": true, "reason": "r", "results": {"a": "1"}, "seen": row("x"),
    }));
    assert!(matches!(refusal(&with_results), RegisterError::Blocked));
    let with_reason = submission(json!({
        "interface": "webgpu", "label": "L", "reason": "r", "results": {"a": "1"}, "seen": row("x"),
    }));
    assert!(matches!(refusal(&with_reason), RegisterError::Blocked));
    let without_reason = submission(json!({
        "interface": "webgpu", "label": "L", "blocked": true, "seen": row("firefox"),
    }));
    assert!(matches!(refusal(&without_reason), RegisterError::Text(field) if field == "reason"));
}

#[test]
fn a_value_the_registry_has_no_name_for_is_written_quoted_and_reads_back() {
    let (_dir, registry) = registry(REGISTRY);
    let mut seen = row("netscape");
    seen["os"] = json!("null");
    seen["gpu"] = json!("vendor: new");
    let new = submission(json!({
        "interface": "webgpu-clear", "label": "L", "results": {"a": "1"}, "seen": seen,
    }));
    assert_eq!(registry.register(&new).unwrap(), Outcome::Added(3));
    let written = text(&registry);
    assert!(written.contains("      - browser: \"netscape\"\n"), "{written}");
    assert!(written.contains("        os: \"null\"\n"), "{written}");
    assert!(written.contains("        gpu: \"vendor: new\"\n"), "{written}");
    assert!(written.contains("        backend: vulkan\n"), "{written}");
    // The same submission again is a sighting already on record, so the quoted values read back as given.
    assert!(matches!(registry.register(&new).unwrap(), Outcome::Present(_)));
}

#[test]
fn a_row_the_registry_cannot_read_or_quote_is_refused() {
    let mut stray = row("firefox");
    stray["colour"] = json!("blue");
    let unknown = submission(json!({
        "interface": "webgpu", "label": "L", "results": {"a": "1"}, "seen": stray,
    }));
    assert!(matches!(refusal(&unknown), RegisterError::Row(_)));
    let mut multiline = row("firefox");
    multiline["device"] = json!("one\ntwo");
    let refused = refusal(&submission(json!({
        "interface": "webgpu", "label": "L", "results": {"a": "1"}, "seen": multiline,
    })));
    assert!(matches!(&refused, RegisterError::Text(field) if field == "device"));
    assert_eq!(
        refused.to_string(),
        "device must be 1 to 200 characters with no control characters",
    );
}

#[test]
fn an_added_submission_leaves_no_staged_file_behind() {
    let (dir, registry) = registry(REGISTRY);
    let new = signature("webgpu-clear", r#"{"a": "1"}"#, "firefox");
    assert_eq!(registry.register(&new).unwrap(), Outcome::Added(3));
    assert!(!dir.path().join("signatures.yaml.partial").exists());
}

#[test]
fn a_staged_file_that_cannot_be_written_leaves_the_registry_as_it_was() {
    let (dir, registry) = registry(REGISTRY);
    // A directory where the staged file goes makes writing it fail, after the registry has been read.
    fs_err::create_dir(dir.path().join("signatures.yaml.partial")).unwrap();
    let new = signature("webgpu-clear", r#"{"a": "1"}"#, "firefox");
    assert!(matches!(registry.register(&new).unwrap_err(), RegisterError::Io(_)));
    assert_eq!(text(&registry), REGISTRY);
}

#[test]
fn a_registry_that_cannot_be_read_parsed_or_laid_out_is_not_the_submissions_fault() {
    let new = signature("webgpu-clear", r#"{"a": "1"}"#, "firefox");

    let missing = Registry::new(PathBuf::from("no-such-dir-for-et-gpu-probe-server/signatures.yaml"));
    let refused = missing.register(&new).unwrap_err();
    assert!(matches!(refused, RegisterError::Io(_)) && !refused.is_rejection());

    let (_dir, unparsable) = registry("signatures: [\n");
    assert!(matches!(
        unparsable.register(&new).unwrap_err(),
        RegisterError::Parse(_),
    ));

    let flow = "signatures:\n  - {interface: webgpu-clear, label: F, results: {a: \"1\"}, seen: []}\n";
    let (_dir, flowing) = registry(flow);
    let refused = flowing.register(&new).unwrap_err();
    assert!(matches!(refused, RegisterError::Layout(0)));
    assert!(!refused.is_rejection());
}

#[test]
fn a_seen_list_another_entry_aliases_is_not_added_to() {
    // The second entry's `seen` is an alias of the first's, so a row added to the first would read back in both.
    let shared = concat!(
        "signatures:\n",
        "  - interface: webgpu-clear\n    label: \"A\"\n    seen: &places\n",
        "      - browser: chrome\n        os: linux\n        cpu_arch: x86_64\n        gpu: intel\n",
        "        backend: vulkan\n        window: normal\n",
        "    results:\n      a: \"1\"\n",
        "  - interface: webgpu-clear\n    label: \"B\"\n    seen: *places\n    results:\n      a: \"2\"\n",
    );
    let (_dir, aliased) = registry(shared);
    let new = signature("webgpu-clear", r#"{"a": "1"}"#, "firefox");
    assert!(matches!(
        aliased.register(&new).unwrap_err(),
        RegisterError::Unwritable(0),
    ));
    assert_eq!(text(&aliased), shared);
}

#[test]
fn an_empty_list_the_text_cannot_be_added_to_leaves_the_registry_as_it_was() {
    let new = signature("webgpu-clear", r#"{"a": "1"}"#, "firefox");

    let (_dir, empty) = registry("signatures: []\n");
    assert!(matches!(
        empty.register(&new).unwrap_err(),
        RegisterError::Unwritable(0),
    ));
    assert_eq!(text(&empty), "signatures: []\n");

    let unseen =
        "signatures:\n  - interface: webgpu-clear\n    label: \"F\"\n    seen: []\n    results:\n      a: \"1\"\n";
    let (_dir, never_seen) = registry(unseen);
    let refused = never_seen.register(&new).unwrap_err();
    assert!(matches!(refused, RegisterError::Unwritable(0)) && !refused.is_rejection());
    assert_eq!(text(&never_seen), unseen);
}

#[test]
fn text_past_ascii_is_written_escaped_and_reads_back_the_same() {
    let (_dir, registry) = registry(REGISTRY);
    let label = "accent \u{e9} \u{1d11e} \"quoted\" back\\slash";
    let new = |browser: &str| {
        submission(json!({"interface": "webgpu-clear", "label": label, "results": {"a": "1"}, "seen": row(browser)}))
    };
    assert_eq!(registry.register(&new("firefox")).unwrap(), Outcome::Added(3));
    let written = text(&registry);
    assert!(written.is_ascii());
    // The label as the file holds it: each character past ASCII as its escape, then the quote and backslash escaped.
    let escaped = "label: \"accent \\u00e9 \\U0001d11e \\\"quoted\\\" back\\\\slash\"";
    assert!(written.contains(escaped), "{written}");
    // A second sighting finds the entry and names it by its label as read back from the file.
    assert_eq!(
        registry.register(&new("chrome")).unwrap(),
        Outcome::Sighted(label.to_owned()),
    );
}

#[test]
fn long_text_is_folded_within_the_line_width_and_reads_back_the_same() {
    let (_dir, registry) = registry(REGISTRY);
    let label = format!("{}  two spaces stay together", "word ".repeat(34).trim_end());
    let reason = format!("{} unbroken", "y".repeat(125));
    let mut seen = row("firefox");
    seen["device"] = json!("phone ".repeat(30).trim_end());
    let new = submission(json!({
        "interface": "webgl2", "label": label, "blocked": true, "reason": reason, "seen": seen,
    }));
    assert_eq!(registry.register(&new).unwrap(), Outcome::Added(3));
    let written = text(&registry);
    let added = written.strip_prefix(REGISTRY).unwrap();
    // Only the reason's first word, too long to fit after its key, runs past the width, on a line of its own.
    let wide: Vec<&str> = added.lines().filter(|line| line.len() > 120).collect();
    assert_eq!(wide, [format!("    reason: \"{}", "y".repeat(125))]);
    // The label, the device and the reason each take two lines.
    assert_eq!(added.lines().count(), 16);
    assert!(added.contains("word  two spaces"));
    let resubmitted = submission(json!({
        "interface": "webgl2", "label": label, "blocked": true, "reason": reason, "seen": row("chrome"),
    }));
    assert_eq!(registry.register(&resubmitted).unwrap(), Outcome::Sighted(label));
}

#[test]
fn writers_that_share_no_registry_value_lose_none_of_each_others_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signatures.yaml");
    fs_err::write(&path, REGISTRY).unwrap();
    // Each thread holds a registry of its own, as a second process would, so only the lock file keeps them apart.
    let writers: Vec<_> = (0_u32..8)
        .map(|writer| {
            let registry = Registry::new(path.clone());
            std::thread::spawn(move || {
                let mut seen = row("firefox");
                seen["device"] = json!(format!("machine {writer}"));
                let results = json!({"multiply_add": "33800000", "fma": "33800000"});
                let sighting = json!({"interface": "webgpu-split", "label": "L", "results": results, "seen": seen});
                registry.register(&submission(sighting)).unwrap()
            })
        })
        .collect();
    for writer in writers {
        assert!(matches!(writer.join().unwrap(), Outcome::Sighted(_)));
    }
    let after = fs_err::read_to_string(&path).unwrap();
    for writer in 0_u32..8 {
        assert!(
            after.contains(&format!("device: \"machine {writer}\"")),
            "row {writer} was lost",
        );
    }
}

#[test]
fn a_submission_carrying_a_field_the_registry_does_not_know_does_not_read() {
    let stray = json!({"interface": "webgpu", "label": "L", "results": {}, "seen": {}, "colour": "red"});
    let refused = serde_json::from_value::<Submission>(stray).unwrap_err();
    assert!(refused.to_string().contains("colour"));
    let not_a_map = json!({"interface": "webgpu", "label": "L", "results": ["a"], "seen": {}});
    let refused = serde_json::from_value::<Submission>(not_a_map).unwrap_err();
    assert!(refused.to_string().contains("a map of result names to values"));
}
