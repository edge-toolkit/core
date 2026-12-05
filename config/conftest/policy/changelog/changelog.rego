# CHANGELOG.md, held to naming only crates a consumer can build on.
# Run with `--namespace changelog` over CHANGELOG.md, `--combine`d and parsed with `ignore`, which hands the file over
# as its lines; the `Original` field of each is the line's text. Which crates are internal or test support is decided
# by the cargo policy's predicates, so the two never disagree.
package changelog

import data.cargo
import data.paths

# Every word on a line shaped like one of this repo's crate names.
# A crate may be written as its package name or as the Rust path it is imported by, where each `-` is a `_`.
crate_word_pattern := `\b(?:et|int)[-_][a-z0-9]+(?:[-_][a-z0-9]+)*\b`

# The crates CHANGELOG.md mentions that a consumer never sees, by package name.
hidden_crate contains name if {
	some file in paths.files
	endswith(file.path, "CHANGELOG.md")
	some line in file.contents
	some word in regex.find_n(crate_word_pattern, line.Original, -1)
	name := replace(word, "_", "-")
	hidden(name)
}

hidden(name) if cargo.internal_crate_name(name)

hidden(name) if cargo.is_test_support_crate(name)

remedy := "drop the mention, or the entry if it is only about that crate"

# CHANGELOG.md must not mention an internal or test-support crate.
# The int- tools are never published, and the test-support crates carry no compatibility guarantee, so nothing that
# changes in either is anything a consumer has to act on.
deny contains msg if {
	some name in hidden_crate
	msg := $"CHANGELOG.md: mentions \"{name}\", which consumers never use; {remedy}"
}
