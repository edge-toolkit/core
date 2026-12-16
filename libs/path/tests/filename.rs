//! Covers `Filename`: that it holds only a plain name, and gives back the name it was made from.
#![cfg(test)]

use et_path::{Filename, FilenameError};
use pretty_assertions::assert_eq;

#[test]
fn a_plain_name_is_a_filename_and_reads_back() {
    let filename = Filename::try_new("results-2.json").unwrap();
    assert_eq!(filename.as_ref(), "results-2.json");
    assert_eq!(filename.to_string(), "results-2.json");
    assert_eq!(Filename::try_from("results-2.json"), Ok(filename));
}

#[test]
fn a_filename_holds_only_the_characters_its_schema_lists() {
    for character in '\0'..='\x7f' {
        let listed = character.is_ascii_alphanumeric() || "._-+@".contains(character);
        assert_eq!(
            (character, Filename::try_new(format!("a{character}b")).is_ok()),
            (character, listed),
        );
    }
}

#[test]
fn a_filename_is_at_most_255_bytes_long() {
    let longest = "a".repeat(255);
    assert_eq!(Filename::try_new(longest.as_str()).unwrap().as_ref(), longest);
    assert_eq!(
        Filename::try_new("a".repeat(256)),
        Err(FilenameError::PredicateViolated),
    );
}

#[test]
fn a_name_that_is_not_plain_is_no_filename() {
    for name in [
        "",
        ".",
        "..",
        "...",
        "results.",
        "a/b",
        r"a\b",
        "my file.txt",
        "$(id)",
        "con",
        "nul.txt",
        "a]b",
        "r\u{e9}sum\u{e9}",
    ] {
        assert_eq!(Filename::try_new(name), Err(FilenameError::PredicateViolated));
    }
}
