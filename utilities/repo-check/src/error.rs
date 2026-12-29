//! The crate's error type and its foreign-error conversions.

/// Errors raised by `et-int-repo-check`.
#[derive(Debug, thiserror::Error)]
#[expect(
    clippy::error_impl_error,
    reason = "one internal binary with a single error type; every check returns it, so `Error` names it plainly",
)]
pub enum Error {
    /// Carries the count so the process exits non-zero once, after every check has had its say.
    #[error("repo-check: {0} problem(s) found")]
    Failures(usize),

    #[error(transparent)]
    Command(#[from] command_error::Error),
    #[error(transparent)]
    Date(#[from] jiff::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Regex(#[from] regex::Error),
    #[error(transparent)]
    TomlRead(#[from] toml::de::Error),
    #[error(transparent)]
    TomlWrite(#[from] toml::ser::Error),
    #[error(transparent)]
    Utf8(#[from] std::string::FromUtf8Error),
}
