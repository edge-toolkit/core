# Unit tests for the tool and [vars]/[env] rules of the mise policy, run by `conftest verify`.
#
# Two things here cannot be reached by running the real task. The `is_mise` path predicate normalises the
# backslash separators conftest reports only when it is handed the `.mise` DIRECTORY, which no Linux or macOS
# run produces; that normalisation gates every rule in the package, so losing it empties the whole policy on one
# lane alone. And the regex rules -- the install-path drift scan, the unescaped `$` -- all fail open, so a broken
# pattern reads exactly like a clean config in a run over files that already comply.
package mise_test

import data.mise

config(path, contents) := [{"path": path, "contents": contents}]

task(name, body) := {"tasks": {name: body}}

reports(msgs, fragment) if {
	some msg in msgs
	contains(msg, fragment)
}

# conftest reports native separators when walking a directory, so a Windows lane sees `.mise\config.toml`.
# Every rule in the package hangs off this predicate, so the normalisation is the policy's on/off switch there.
test_windows_separators_still_match_the_mise_config if {
	msgs := mise.deny with input as config(".mise\\config.toml", task("probe", {"run": "compgen -c"}))
	reports(msgs, "compgen")
}

test_posix_separators_match_the_mise_config if {
	msgs := mise.deny with input as config(".mise/config.toml", task("probe", {"run": "compgen -c"}))
	reports(msgs, "compgen")
}

test_a_path_outside_mise_is_ignored if {
	msgs := mise.deny with input as config("config/other.toml", task("probe", {"run": "compgen -c"}))
	count(msgs) == 0
}

# python is the one tool that has to carry a patch, because mise only symlinks the X.Y alias on some platforms.
test_python_pinned_to_a_minor_is_flagged if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"python": "3.13"}})
	reports(msgs, "full version triple")
}

test_python_pinned_to_a_triple_is_accepted if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"python": "3.13.1"}})
	count(msgs) == 0
}

test_python_triple_is_read_out_of_the_table_form_too if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"python": {"version": "3.13.1"}}})
	count(msgs) == 0
}

# An install path names a tool's version as a path segment, which has to track the [tools] pin.
test_install_path_matching_the_pin_is_clean if {
	contents := {"tools": {"ripgrep": "14.1.1"}, "vars": {"rg": "installs/ripgrep/14.1.1/bin"}}
	msgs := mise.deny with input as config(".mise/config.toml", contents)
	count(msgs) == 0
}

test_install_path_behind_the_pin_is_flagged if {
	contents := {"tools": {"ripgrep": "14.1.1"}, "vars": {"rg": "installs/ripgrep/14.1.0/bin"}}
	msgs := mise.deny with input as config(".mise/config.toml", contents)
	reports(msgs, "keep them in sync")
}

# mise flattens `:` and `/` into `-` to name an install dir, and the github backend flattens `_` as well.
test_underscore_flattened_install_dir_is_recognised if {
	drifted := "installs/github-brechtsanders-winlibs-mingw/12.0/bin"
	contents := {"tools": {"github:brechtsanders/winlibs_mingw": "13.0"}, "vars": {"cc": drifted}}
	msgs := mise.deny with input as config(".mise/config.toml", contents)
	reports(msgs, "keep them in sync")
}

# mise expands `$name` in a [vars] value when it loads the config, so a shell variable there must be `$$name`.
# The first case is the tsgolint_env regression itself: the command substitution escaped, the variable not.
test_bare_shell_variable_in_a_var_is_flagged if {
	value := "dir=\"$$(mise where npm:x)\"\nexport X_PATH=\"$dir/x.exe\""
	msgs := mise.deny with input as config(".mise/config.toml", {"vars": {"x_env": value}})
	reports(msgs, `[vars] "x_env" has unescaped $dir`)
}

test_braced_expansion_in_a_var_is_flagged if {
	value := `if [ "${OS:-}" = "Windows_NT" ]; then echo win; fi`
	msgs := mise.deny with input as config(".mise/config.toml", {"vars": {"os_sh": value}})
	reports(msgs, "has unescaped ${OS")
}

# mise's directive-table form loads its `default` exactly as it loads a plain string value.
test_table_form_default_in_a_var_is_flagged if {
	contents := {"vars": {"x_env": {"default": "echo $HOME"}}}
	msgs := mise.deny with input as config(".mise/config.toml", contents)
	reports(msgs, `[vars] "x_env" has unescaped $HOME`)
}

# `$$` pairs off first, so a third `$` is still a bare one: mise renders `$$$x` as `$` then expands `$x`.
test_odd_run_of_dollars_in_a_var_is_flagged if {
	msgs := mise.deny with input as config(".mise/config.toml", {"vars": {"odd": "echo $$$x"}})
	reports(msgs, "has unescaped $x")
}

test_doubled_dollars_in_a_var_are_accepted if {
	value := `src="$$(mise where x)"; [ "$${OS:-}" = "Windows_NT" ] && echo "$$src"`
	msgs := mise.deny with input as config(".mise/config.toml", {"vars": {"x_sh": value}})
	count(msgs) == 0
}

# mise leaves a command substitution and a positional parameter alone, so neither needs escaping.
test_command_substitution_and_positionals_in_a_var_are_accepted if {
	value := "dirname $(xcrun --find clang) $1"
	msgs := mise.deny with input as config(".mise/config.toml", {"vars": {"clang": value}})
	count(msgs) == 0
}

# A task `run` body gets no config-load expansion, and an [env] value names the environment on purpose.
test_run_bodies_and_env_values_keep_single_dollars if {
	contents := object.union(task("probe", {"run": "echo $HOME"}), {"env": {"TOOL_HOME": "$HOME/tool"}})
	msgs := mise.deny with input as config(".mise/config.toml", contents)
	count(msgs) == 0
}

# The Windows target envs require the os scope, so the general ban does not reach them.
test_a_windows_target_env_needs_no_allowlist_for_its_scope if {
	tools := {"tools": {"conda:nasm": {"version": "2.16.03", "os": ["windows"]}}}
	msgs := mise.deny with input as config(".mise/config.msvc.toml", tools)
	count(msgs) == 0
}

# Outside the Windows target envs the scope is still banned unless allowlisted.
test_os_scope_outside_a_windows_target_env_still_needs_the_allowlist if {
	tools := {"tools": {"conda:nasm": {"version": "2.16.03", "os": ["windows"]}}}
	msgs := mise.deny with input as config(".mise/config.toml", tools)
	reports(msgs, `tool "conda:nasm" is os-scoped`)
}

windows_scope_missing(name) := $`tool "{name}" must set os = ["windows"]`

test_a_bare_version_pin_in_a_windows_target_env_is_flagged if {
	msgs := mise.deny with input as config(".mise/config.mingw.toml", {"tools": {"conda:m2-sed": "4.9.1"}})
	reports(msgs, windows_scope_missing("conda:m2-sed"))
}

test_a_scope_naming_more_than_windows_is_flagged if {
	tools := {"tools": {"conda:nasm": {"version": "2.16.03", "os": ["linux", "windows"]}}}
	msgs := mise.deny with input as config(".mise/config.msvc.toml", tools)
	reports(msgs, windows_scope_missing("conda:nasm"))
}

# Each entry of a tool array is its own spec, so one unscoped entry is enough to fail.
test_an_unscoped_entry_of_a_tool_array_is_flagged if {
	rust := [{"version": "stable", "os": ["windows"]}, {"version": "nightly"}]
	msgs := mise.deny with input as config(".mise/config.msvc.toml", {"tools": {"rust": rust}})
	reports(msgs, windows_scope_missing("rust"))
}

test_a_fully_scoped_tool_array_passes if {
	rust := [{"version": "stable", "os": ["windows"]}, {"version": "nightly", "os": ["windows"]}]
	msgs := mise.deny with input as config(".mise/config.mingw.toml", {"tools": {"rust": rust}})
	count(msgs) == 0
}

# conftest reports native separators on Windows, which the paths helper normalises before the env list is consulted.
test_windows_separators_still_name_the_windows_target_env if {
	msgs := mise.deny with input as config(`.mise\config.mingw.toml`, {"tools": {"conda:m2-sed": "4.9.1"}})
	reports(msgs, windows_scope_missing("conda:m2-sed"))
}

# Any other config may leave its tools unscoped.
test_other_configs_need_no_windows_scope if {
	msgs := mise.deny with input as config(".mise/config.toml", {"tools": {"conda:m2-sed": "4.9.1"}})
	not reports(msgs, windows_scope_missing("conda:m2-sed"))
}
