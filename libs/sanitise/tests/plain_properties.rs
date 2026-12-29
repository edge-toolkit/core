//! Property tests that what this crate calls plain or quotable reads back unchanged where the workspace puts it.
//!
//! The example tests show each rule is consulted; these hold the checks to what their names promise, over names made
//! of the characters that matter to a shell, a filesystem and a path. The character set a plain name may use is
//! written out here, apart from either library, so a library that grows more permissive shows up as a failure.
#![cfg(test)]

use std::path::{Component, Path, PathBuf};

use et_sanitise::{escape_in_double_quotes, is_plain_name, is_plain_path, is_quotable_path};
use pretty_assertions::assert_eq;
use proptest::collection::vec;
use proptest::prelude::{Strategy, any, prop_oneof, proptest};

/// Every character a plain name may hold.
///
/// They are those POSIX lets a bare word hold as itself, less the `/` and `:` that a Windows filename may not and the
/// `]` a URL reserves.
const PLAIN_CHARACTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._-+@";

/// Any name, often made of the characters a shell, a filesystem or a path gives a meaning to.
fn any_name() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<String>(),
        "[A-Za-z0-9 ._:/\\\\$`\"',;&|<>()*?~#%=+@!^{}\\[\\]-]{0,8}",
        "(?i)(con|prn|aux|nul|com[1-9]|lpt[1-9])(\\.[a-z]{0,3})?",
        "[A-Za-z0-9._-]{1,8}",
    ]
}

/// Any path, often of the characters a shell gives a meaning to inside double quotes, or that separate a path.
#[expect(
    clippy::single_call_fn,
    reason = "names what a quotable path ranges over, beside the strategy for names",
)]
fn any_path() -> impl Strategy<Value = String> {
    prop_oneof![any::<String>(), "[A-Za-z0-9 ./\\\\:~$`\",;'\n\t-]{0,12}",]
}

proptest! {
    /// A plain name is a bare shell word that reads back as itself, made only of the plain characters.
    #[test]
    fn a_plain_name_is_one_bare_word_of_plain_characters(name in any_name()) {
        if is_plain_name(&name) {
            assert!(name.chars().all(|character| PLAIN_CHARACTERS.contains(character)));
            assert_eq!(shlex::split(&name), Some(vec![name.clone()]));
        }
    }

    /// A plain name is one name: a single component of a path, not `.` or `..`, kept whole on every filesystem.
    #[test]
    fn a_plain_name_is_one_whole_component(name in any_name()) {
        if is_plain_name(&name) {
            let components: Vec<Component<'_>> = Path::new(&name).components().collect();
            assert_eq!(components, [Component::Normal(name.as_ref())]);
            let windows = sanitize_filename::Options {
                windows: true,
                truncate: true,
                replacement: "",
            };
            assert_eq!(sanitize_filename::sanitize_with_options(&name, windows), name);
        }
    }

    /// Plain names make a plain path, and one name that is not plain makes it not plain, wherever it sits.
    #[test]
    fn a_path_is_plain_exactly_when_its_names_are(
        names in vec(any_name(), 1..5),
        root in any::<bool>(),
    ) {
        let mut path = PathBuf::from(if root { "/" } else { "" });
        path.extend(&names);
        let plain = names.iter().all(|name| is_plain_name(name));
        // A name that is itself a path, or `.` or `..`, is not one name, and is left to the property above.
        let each_one_name = names.iter().all(|name| {
            let components: Vec<Component<'_>> = Path::new(name).components().collect();
            components == [Component::Normal(name.as_ref())]
        });
        if each_one_name {
            assert_eq!(is_plain_path(&path), plain);
        }
    }

    /// A quotable path is one item of a comma-separated list, and reads back unchanged from double quotes once escaped.
    #[test]
    fn a_quotable_path_reads_back_unchanged_in_double_quotes(path in any_path()) {
        if is_quotable_path(Path::new(&path)) {
            assert_eq!(path.split(',').count(), 1);
            // What a POSIX shell reads the path as, written inside double quotes.
            let written = format!("\"{}\"", escape_in_double_quotes(&path));
            assert_eq!(shlex::split(&written), Some(vec![path]));
        }
    }
}
