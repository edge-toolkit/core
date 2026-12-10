//! Property tests that a storage request's agent id and filename name a key inside that agent's bucket, and no other.
//!
//! They test the names as the routes take them from a request path, with no store behind them: the key is what every
//! backend is asked for, so a key confined to the bucket is a request confined to it, whichever backend serves it. The
//! names are any strings at all, not only those an HTTP router would deliver, weighted towards the characters a path is
//! made of, so the confinement does not lean on how a router decodes a path.
#![cfg(test)]

use et_storage_service::StorageError;
use et_storage_service::routes::{object_path, validate_names};
use object_store::path::{Path, PathPart};
use pretty_assertions::{assert_eq, assert_ne};
use proptest::prelude::{Strategy, any, prop_oneof, proptest};

/// An agent id as an agent would choose one.
const PLAIN_AGENT_ID: &str = "[A-Za-z0-9_-][A-Za-z0-9._-]{0,15}";
/// A filename as a module would choose one.
///
/// Its fixed `file` prefix keeps every stem off the names Windows reserves, such as `con` or `nul`, which are refused.
const PLAIN_FILENAME: &str = "file[A-Za-z0-9_-]{0,8}\\.[a-z]{1,4}";

/// The key a request naming `agent_id` and `filename` reaches, once the names have passed validation.
fn object_key(agent_id: &str, filename: &str) -> Result<Path, StorageError> {
    let filename = validate_names(agent_id, filename)?;
    Ok(object_path(agent_id, &filename))
}

/// Any name, often of the characters that separate, step out of or escape a path, or of a plain name's.
///
/// Dots alone are a case of their own, and plain characters let the properties meet accepted names as well as refused
/// ones.
fn any_name() -> impl Strategy<Value = String> {
    prop_oneof![any::<String>(), "[./\\\\%a:]{0,6}", "\\.{0,2}", "[A-Za-z0-9._ -]{0,8}",]
}

proptest! {
    /// A key the names are accepted for is the agent's bucket, then the filename, and nothing more.
    ///
    /// Each part is as `object_store` makes one, so neither is `.` or `..` or holds a separator, and the key is one
    /// level inside the bucket, which is the agent id's part alone.
    #[test]
    fn an_accepted_key_is_the_filename_inside_the_agents_bucket(agent_id in any_name(), filename in any_name()) {
        if let Ok(key) = object_key(&agent_id, &filename) {
            let parts: Vec<PathPart<'_>> = key.parts().collect();
            assert_eq!(parts, [PathPart::from(agent_id.as_str()), PathPart::from(filename.as_str())]);
        }
    }

    /// Two different requests that are both accepted never name the same key.
    #[test]
    fn different_names_never_share_a_key(
        first in (any_name(), any_name()),
        second in (any_name(), any_name()),
    ) {
        if first != second
            && let (Ok(first_key), Ok(second_key)) = (object_key(&first.0, &first.1), object_key(&second.0, &second.1))
        {
            assert_ne!(first_key, second_key);
        }
    }

    /// A plain agent id and filename are accepted, so the properties above are not met by refusing everything.
    #[test]
    fn plain_names_are_accepted(agent_id in PLAIN_AGENT_ID, filename in PLAIN_FILENAME) {
        let key = object_key(&agent_id, &filename).unwrap();
        assert_eq!(key.as_ref(), format!("{agent_id}/{filename}"));
    }
}
