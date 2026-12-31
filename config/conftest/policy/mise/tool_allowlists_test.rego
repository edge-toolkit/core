# Unit tests for the mise policy's tool allowlists, run by `conftest verify`.
# Each list is read by one rule, so each gets a tool it names, which that rule must let through, and one it does not.
# They share `package mise_test`, and so its `config` and `reports` helpers.
package mise_test

import data.mise

test_a_listed_cargo_tool_may_build_from_source if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"cargo:wasm-opt": "0.116.1"}})
	count(msgs) == 0
}

test_an_unlisted_cargo_tool_may_not_build_from_source if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"cargo:probe": "1.0.0"}})
	reports(msgs, `tool "cargo:probe" builds from source`)
}

forge_tool := {"version": "1.0.0", "url": "https://github.com/example/probe/releases/download/v1/probe.tar.gz"}

test_a_listed_http_tool_may_fetch_from_a_forge if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"http:augeas": forge_tool}})
	count(msgs) == 0
}

test_an_unlisted_http_tool_may_not_fetch_from_a_forge if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"http:probe": forge_tool}})
	reports(msgs, `tool "http:probe" fetches`)
}

forge_platform_tool := {"version": "1.0.0", "platforms": {"linux-x64": {"url": forge_tool.url}}}

test_a_listed_http_tool_may_fetch_one_platform_from_a_forge if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"http:augeas": forge_platform_tool}})
	count(msgs) == 0
}

test_an_unlisted_http_tool_may_not_fetch_one_platform_from_a_forge if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"http:probe": forge_platform_tool}})
	reports(msgs, `tool "http:probe" fetches`)
}

linux_only := {"version": "1.0.0", "os": ["linux"]}

test_a_listed_tool_may_be_os_scoped if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"github:uutils/findutils": linux_only}})
	count(msgs) == 0
}

test_an_unlisted_tool_may_not_be_os_scoped if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"github:example/probe": linux_only}})
	reports(msgs, `tool "github:example/probe" is os-scoped`)
}
