//! A single file's name, held to what every filesystem and shell takes as written.
#![expect(
    clippy::exhaustive_enums,
    clippy::impl_trait_in_params,
    reason = "nutype generates `FilenameError` as an exhaustive enum, and `try_new` taking an `impl Into<String>`",
)]

use et_sanitise::is_plain_name;
use nutype::nutype;

/// The description a [`Filename`]'s schema carries.
///
/// The generators copy it onto one line of the spec and of each client, so it is kept short enough for those lines to
/// stay within the line limit.
#[cfg(feature = "openapi-spec")]
const DESCRIPTION: &str =
    "ASCII letters, digits, `.`, `_`, `-`, `+` and `@`; not `.`, `..` or a reserved Windows name.";

/// One file's name, which only [`is_plain_name`] lets in.
///
/// That is heavily restricted: ASCII letters and digits, not empty, not a name Windows reserves such as `con`, and of
/// punctuation only what a name needs:
///
/// - `.` separates a name from its extension, as in `results.json`, which is how a file's kind is told.
/// - `-` and `_` join the words of a name, since a space is refused.
/// - `+` separates a version's build metadata, as in `model-1.2.0+cpu.onnx`.
/// - `@` opens an npm scope, as in `@edge-toolkit`, the directory every module package is published under.
///
/// So it holds no separator of any platform, is never `.` or `..`, and reads back as itself from a shell command, on
/// every filesystem and in a URL path.
#[nutype(
    validate(predicate = |name| is_plain_name(name)),
    derive(AsRef, Clone, Debug, Display, Eq, PartialEq, TryFrom),
)]
pub struct Filename(String);

/// The `OpenAPI` schema of a [`Filename`]: a string of its characters, described by the rest of its rules.
///
/// The pattern asks for a last character other than `.`, which Windows drops from the end of a name, and that refuses
/// `.` and `..` as well: a URL drops either as a path segment, so a client has to catch them before it sends one. It
/// holds no lookahead, which many regex engines lack, so the names Windows reserves are left to the description. The
/// length is the 255 bytes most filesystems hold a name to, which for ASCII is as many characters.
#[cfg(feature = "openapi-spec")]
impl utoipa::PartialSchema for Filename {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .pattern(Some("^[A-Za-z0-9._+@-]*[A-Za-z0-9_+@-]$"))
            .max_length(Some(255))
            .description(Some(DESCRIPTION))
            .into()
    }
}

#[cfg(feature = "openapi-spec")]
impl utoipa::ToSchema for Filename {}
