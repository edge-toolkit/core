package mise_windows_env_test

import data.mise_windows_env

config(path, tools) := [{"path": path, "contents": {"tools": tools}}]

reports(msgs, name) if {
	some msg in msgs
	contains(msg, $`tool "{name}" must set os = ["windows"]`)
}

test_a_windows_scoped_tool_passes if {
	tools := {"conda:nasm": {"version": "2.16.03", "os": ["windows"]}}
	count(mise_windows_env.deny) == 0 with input as config(".mise/config.msvc.toml", tools)
}

test_a_bare_version_pin_is_flagged if {
	msgs := mise_windows_env.deny with input as config(".mise/config.mingw.toml", {"conda:m2-sed": "4.9.1"})
	reports(msgs, "conda:m2-sed")
}

test_a_scope_naming_more_than_windows_is_flagged if {
	tools := {"conda:nasm": {"version": "2.16.03", "os": ["linux", "windows"]}}
	msgs := mise_windows_env.deny with input as config(".mise/config.msvc.toml", tools)
	reports(msgs, "conda:nasm")
}

# Each entry of a tool array is its own spec, so one unscoped entry is enough to fail.
test_an_unscoped_entry_of_a_tool_array_is_flagged if {
	rust := [{"version": "stable", "os": ["windows"]}, {"version": "nightly"}]
	msgs := mise_windows_env.deny with input as config(".mise/config.msvc.toml", {"rust": rust})
	reports(msgs, "rust")
}

test_a_fully_scoped_tool_array_passes if {
	rust := [{"version": "stable", "os": ["windows"]}, {"version": "nightly", "os": ["windows"]}]
	count(mise_windows_env.deny) == 0 with input as config(".mise/config.mingw.toml", {"rust": rust})
}

# conftest reports native separators on Windows, which the paths helper normalises before the env list is consulted.
test_windows_separators_still_name_the_env if {
	msgs := mise_windows_env.deny with input as config(`.mise\config.mingw.toml`, {"conda:m2-sed": "4.9.1"})
	reports(msgs, "conda:m2-sed")
}

# Any other config may leave its tools unscoped.
test_other_configs_are_not_checked if {
	count(mise_windows_env.deny) == 0 with input as config(".mise/config.toml", {"conda:m2-sed": "4.9.1"})
}
