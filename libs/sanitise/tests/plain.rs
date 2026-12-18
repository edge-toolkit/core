//! Covers what this crate adds to its two libraries: that a name has to pass both, which parts of a path are names,
//! and the rule of its own that a path nobody here chose is held to.
//!
//! What each library rejects is its own tests' to prove; one name per library is enough to show it is consulted.
#![cfg(test)]

use std::path::Path;

use et_sanitise::{escape_in_double_quotes, is_plain_name, is_plain_path, is_quotable_path};
use pretty_assertions::assert_eq;

#[test]
fn a_name_passes_only_when_both_libraries_accept_it() {
    assert!(is_plain_name("math1-sender_v2.0"));
    // sanitize-filename's Windows rules, applied whatever the host.
    assert!(!is_plain_name("con"));
    // shlex's bare words, which sanitize-filename alone would allow.
    assert!(!is_plain_name("mod$(id)"));
    // ASCII, which both libraries would allow.
    assert!(!is_plain_name("r\u{e9}sum\u{e9}"));
    // A name at all, and one with no `]` a URL reserves, which both libraries would allow.
    assert!(!is_plain_name(""));
    assert!(!is_plain_name("a]b"));
}

#[test]
fn a_path_is_checked_name_by_name() {
    assert!(is_plain_path(Path::new("/modules/./mine/../math1")));
    assert!(!is_plain_path(Path::new("modules/my mod")));
}

#[test]
fn a_name_that_is_not_utf8_is_not_plain() {
    // A lone byte that starts no UTF-8 sequence, or a lone surrogate, as each platform spells a name.
    #[cfg(unix)]
    let name: std::ffi::OsString = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
    #[cfg(windows)]
    let name: std::ffi::OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0xD800]);
    assert!(!is_plain_path(Path::new(&name)));
    assert!(!is_quotable_path(Path::new(&name)));
}

#[test]
fn a_quotable_path_keeps_what_double_quotes_leave_alone() {
    // What a home or temporary directory holds, which a bare word could not: a space, a `~`, a Windows `\`.
    for path in ["/home/Jo Smith/my mods (old)", "/srv/~app/a;b'c"] {
        assert!(is_quotable_path(Path::new(path)));
    }
    #[cfg(windows)]
    assert!(is_quotable_path(Path::new(r"C:\Users\RUNNER~1\AppData\Local\Temp")));
}

/// A name holding a `\` or a `/` is refused, since the platform that reads it as a separator finds other directories.
#[test]
fn a_name_holding_a_separator_is_refused() {
    assert!(!is_plain_name(r"a\b"));
    assert!(!is_plain_name("a/b"));
    // Where `\` does not separate names, it is part of one.
    #[cfg(unix)]
    for path in [r"/srv/a\b", r"C:\Users\RUNNER~1"] {
        assert!(!is_plain_path(Path::new(path)));
        assert!(!is_quotable_path(Path::new(path)));
    }
    // A `\\?\` path separates names at `\` alone, so its `/` is part of one.
    #[cfg(windows)]
    {
        assert!(!is_plain_path(Path::new(r"\\?\C:\srv\a/b")));
        assert!(!is_quotable_path(Path::new(r"\\?\C:\srv\a/b")));
    }
}

/// A path on a Windows share is quotable on Windows, and reads back as itself from double quotes once escaped.
///
/// A scenario kept on a file share and opened by its share path, as Explorer and PowerShell give it, resolves each of
/// its `module_paths:` under `\\server\share`, and `et-cli` refuses a scenario whose resolved path is not quotable. A
/// rule against `\\` would refuse every such scenario, and an unescaped `\\` would read as `\` and name another path.
#[test]
fn a_path_on_a_windows_share_is_quotable_and_reads_back() {
    for path in [
        r"\\server\share\scenarios\modules",
        r"\\?\UNC\server\share\scenarios\modules",
    ] {
        #[cfg(windows)]
        assert!(is_quotable_path(Path::new(path)));
        let written = format!("\"{}\"", escape_in_double_quotes(path));
        assert_eq!(shlex::split(&written), Some(vec![path.to_owned()]));
    }
}

/// A path that ends in a separator, as tab completion writes a directory, is as good as one that does not.
///
/// A trailing `\` sits right before the closing quote, where a single `\` would escape the quote instead of ending the
/// path, so it reads back only because it is escaped.
#[test]
fn a_path_with_a_trailing_separator_is_accepted_and_reads_back() {
    for path in ["/srv/modules/", "modules/math1/", r"C:\srv\modules\"] {
        let written = format!("\"{}\"", escape_in_double_quotes(path));
        assert_eq!(shlex::split(&written), Some(vec![path.to_owned()]));
    }
    for path in ["/srv/modules/", "modules/math1/"] {
        assert!(is_plain_path(Path::new(path)));
        assert!(is_quotable_path(Path::new(path)));
    }
    // Accepted only where `\` separates names: elsewhere it is part of one.
    #[cfg(windows)]
    {
        assert!(is_plain_path(Path::new(r"C:\srv\modules\")));
        assert!(is_quotable_path(Path::new(r"C:\srv\modules\")));
    }
}

#[test]
fn a_quotable_path_refuses_what_double_quotes_and_lists_do_not() {
    for path in ["/case\";id;echo \"", "/srv/$HOME", "/srv/`id`", "/srv/a,b", "/srv/a\nb"] {
        assert!(!is_quotable_path(Path::new(path)));
    }
}
