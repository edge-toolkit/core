//! Covers the `OpenAPI` schema `Filename` gives an API that takes one.
#![cfg(test)]

use et_path::Filename;
use pretty_assertions::assert_eq;
use serde_json::json;
use utoipa::{PartialSchema as _, ToSchema as _};

#[test]
fn a_filename_is_a_named_string_schema_of_its_characters() {
    assert_eq!(Filename::name(), "Filename");
    assert_eq!(
        serde_json::to_value(Filename::schema()).unwrap(),
        json!({
            "type": "string",
            "maxLength": 255_i32,
            "pattern": "^[A-Za-z0-9._+@-]*[A-Za-z0-9_+@-]$",
            "description":
                "ASCII letters, digits, `.`, `_`, `-`, `+` and `@`; not `.`, `..` or a reserved Windows name.",
        }),
    );
}
