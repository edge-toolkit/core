# Unit tests for the CHANGELOG.md crate policy, run by `conftest verify`.
#
# The real CHANGELOG.md names no hidden crate, which looks the same as a rule that never matches.
package changelog_test

import data.changelog

lines(texts) := [{"Kind": "Path", "Original": t, "Value": t} | some t in texts]

document(texts) := [{"path": "CHANGELOG.md", "contents": lines(texts)}]

flags(msgs, name) if {
	some msg in msgs
	contains(msg, $"mentions \"{name}\"")
}

test_internal_and_test_support_crates_are_rejected if {
	msgs := changelog.deny with input as document([
		"- `et-test-nats` starts a throwaway broker, and `et-ws-test-server` serves the hub in process.",
		"- `et-int-gen` writes the AsyncAPI spec; `int-wasm-cov-wrapper` collects wasm coverage.",
	])
	flags(msgs, "et-test-nats")
	flags(msgs, "et-ws-test-server")
	flags(msgs, "et-int-gen")
	flags(msgs, "int-wasm-cov-wrapper")
}

test_a_crate_named_by_its_rust_path_is_rejected if {
	msgs := changelog.deny with input as document([
		"- a lidar such as the one `et_ws_test_server::lidar` serves, built by `et_int_gen`.",
	])
	flags(msgs, "et-ws-test-server")
	flags(msgs, "et-int-gen")
}

test_published_crates_and_plain_words_are_accepted if {
	msgs := changelog.deny with input as document([
		"- `et-otlp`'s providers are the 0.33 types, and `et-testing-tool` is not test support.",
		"- `et-hub-backplane` takes a point-in-time snapshot, and `et_ws_service::health` answers.",
	])
	count(msgs) == 0
}

test_only_changelog_is_read if {
	other := [{"path": "README.md", "contents": [{"Kind": "Path", "Original": "`et-test-nats`", "Value": ""}]}]
	count(changelog.deny) == 0 with input as other
}
