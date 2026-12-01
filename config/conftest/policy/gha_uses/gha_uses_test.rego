# Unit tests for the local-action input and install-root cross-checks, run by `conftest verify`.
#
# Every real caller already passes declared inputs, so the real task cannot tell a clean repo from a rule that
# stopped resolving actions -- which is exactly what a path-separator change once did on Windows.
package gha_uses_test

import data.gha_uses

action := {
	"path": ".github/actions/install-mise/action.yaml",
	"contents": {
		"inputs": {"install-action-tools": {}},
		"runs": {"steps": [{"run": `echo 'MISE_INSTALLS_DIR=C:\i' >> "$GITHUB_ENV"`}]},
	},
}

calling(inputs) := [action, {
	"path": ".github/workflows/probe.yaml",
	"contents": {"jobs": {"build": {"steps": [{"uses": "$/.github/actions/install-mise", "with": inputs}]}}},
}]

undeclared(msgs) if {
	some msg in msgs
	contains(msg, "declares no such input")
}

misrooted(msgs) if {
	some msg in msgs
	contains(msg, "must sit under the MISE_INSTALLS_DIR")
}

test_a_declared_input_is_accepted if {
	not undeclared(gha_uses.deny) with input as calling({"install-action-tools": "cargo-llvm-cov"})
}

test_an_undeclared_input_is_denied if {
	undeclared(gha_uses.deny) with input as calling({"install-action": "cargo-llvm-cov"})
}

test_windows_separators_still_resolve_the_action if {
	windows := object.union(action, {"path": `.github\actions\install-mise\action.yaml`})
	files := array.concat([windows], array.slice(calling({"install-action": "x"}), 1, 2))
	undeclared(gha_uses.deny) with input as files
}

test_a_composite_action_calling_another_is_checked if {
	caller := {
		"path": ".github/actions/install-mise-tools/action.yaml",
		"contents": {"runs": {"steps": [{"uses": "$/.github/actions/install-mise", "with": {"typo": "x"}}]}},
	}
	undeclared(gha_uses.deny) with input as [action, caller]
}

shell_workflow(shell) := [action, {
	"path": ".github/workflows/probe.yaml",
	"contents": {"jobs": {"build": {"defaults": {"run": {"shell": shell}}, "steps": []}}},
}]

test_a_busybox_path_under_the_exported_root_is_accepted if {
	shell := `${{ runner.os == 'Windows' && 'C:\i\http-busybox\1.37.0\busybox.exe sh -e {0}' || 'bash' }}`
	not misrooted(gha_uses.deny) with input as shell_workflow(shell)
}

test_a_busybox_path_under_another_root_is_denied if {
	shell := `C:\mise\installs\http-busybox\1.37.0\busybox.exe sh -e {0}`
	misrooted(gha_uses.deny) with input as shell_workflow(shell)
}

# A workflow running the local action `uses` under `on`, beside install-mise-tools, which runs install-mise.
filtered(on, uses) := [
	{"path": ".github/actions/install-mise/action.yaml", "contents": {"runs": {"steps": [{"run": "true"}]}}},
	{
		"path": ".github/actions/install-mise-tools/action.yaml",
		"contents": {"runs": {"steps": [{"uses": "$/.github/actions/install-mise"}]}},
	},
	{"path": ".github/workflows/probe.yaml", "contents": {"on": on, "jobs": {"build": {"steps": [{"uses": uses}]}}}},
]

uncovered(msgs, name) if {
	some msg in msgs
	contains(msg, $"must cover the local action \"{name}\"")
}

test_a_paths_filter_naming_each_action_run_is_accepted if {
	on := {"pull_request": {"paths": [".github/actions/install-mise/**", ".github/actions/install-mise-tools/**"]}}
	msgs := gha_uses.deny with input as filtered(on, "$/.github/actions/install-mise-tools")
	count(msgs) == 0
}

test_a_paths_filter_missing_an_action_run_directly_is_denied if {
	on := {"pull_request": {"paths": ["src/**"]}}
	uncovered(gha_uses.deny, "install-mise") with input as filtered(on, "./.github/actions/install-mise")
}

test_a_paths_filter_missing_an_action_another_action_runs_is_denied if {
	on := {"push": {"paths": [".github/actions/install-mise-tools/**"]}}
	msgs := gha_uses.deny with input as filtered(on, "$/.github/actions/install-mise-tools")
	uncovered(msgs, "install-mise")
	not uncovered(msgs, "install-mise-tools")
}

test_a_glob_taking_in_every_action_covers_them_all if {
	on := {"pull_request_target": {"paths": [".github/**"]}}
	msgs := gha_uses.deny with input as filtered(on, "$/.github/actions/install-mise-tools")
	count(msgs) == 0
}

test_an_action_a_negated_glob_takes_out_is_denied if {
	on := {"pull_request": {"paths": [".github/**", "!.github/actions/install-mise/**"]}}
	uncovered(gha_uses.deny, "install-mise") with input as filtered(on, "$/.github/actions/install-mise-tools")
}

# A workflow whose job runs on `runner`, running free-disk-space, which runs free-disk-space-windows on Windows alone.
os_gated(runner) := [
	{"path": ".github/actions/free-disk-space-windows/action.yaml", "contents": {"runs": {"steps": [{"run": "true"}]}}},
	{
		"path": ".github/actions/free-disk-space/action.yaml",
		"contents": {"runs": {"steps": [
			{"if": "runner.os == 'Linux'", "run": "true"},
			{"if": "runner.os == 'Windows'", "uses": "$/.github/actions/free-disk-space-windows"},
		]}},
	},
	{"path": ".github/workflows/probe.yaml", "contents": {
		"on": {"pull_request": {"paths": [".github/actions/free-disk-space/**"]}},
		"jobs": {"build": {"runs-on": runner, "steps": [{"uses": "$/.github/actions/free-disk-space"}]}},
	}},
]

test_an_action_run_only_on_another_os_need_not_be_covered if {
	count(gha_uses.deny) == 0 with input as os_gated("ubuntu-latest")
}

test_an_action_run_on_the_jobs_os_is_denied if {
	uncovered(gha_uses.deny, "free-disk-space-windows") with input as os_gated("windows-latest")
}

test_an_action_run_on_an_os_a_matrix_runner_may_be_is_denied if {
	uncovered(gha_uses.deny, "free-disk-space-windows") with input as os_gated("${{ matrix.os }}")
}

test_an_os_named_in_another_case_is_the_same_os if {
	step := {"if": "runner.os == 'windows'", "uses": "$/.github/actions/free-disk-space-windows"}
	workflow := {"path": ".github/workflows/probe.yaml", "contents": {
		"on": {"pull_request": {"paths": ["src/**"]}},
		"jobs": {"build": {"runs-on": "windows-latest", "steps": [step]}},
	}}
	uncovered(gha_uses.deny, "free-disk-space-windows") with input as [os_gated("ubuntu-latest")[0], workflow]
}

test_a_job_step_run_only_on_another_os_need_not_be_covered if {
	step := {"if": "runner.os == 'Windows'", "uses": "$/.github/actions/free-disk-space-windows"}
	workflow := {"path": ".github/workflows/probe.yaml", "contents": {
		"on": {"pull_request": {"paths": ["src/**"]}},
		"jobs": {"build": {"runs-on": "macos-latest", "steps": [step]}},
	}}
	count(gha_uses.deny) == 0 with input as [os_gated("ubuntu-latest")[0], workflow]
}

test_a_paths_filter_naming_only_an_actions_yaml_is_denied if {
	on := {"pull_request": {"paths": [".github/actions/install-mise/action.yaml"]}}
	uncovered(gha_uses.deny, "install-mise") with input as filtered(on, "./.github/actions/install-mise")
}

test_a_paths_filter_taking_out_an_actions_scripts_is_denied if {
	on := {"pull_request": {"paths": [".github/actions/install-mise/**", "!.github/actions/install-mise/*.sh"]}}
	uncovered(gha_uses.deny, "install-mise") with input as filtered(on, "./.github/actions/install-mise")
}

test_a_workflow_without_a_paths_filter_is_not_checked if {
	msgs := gha_uses.deny with input as filtered({"pull_request": null}, "$/.github/actions/install-mise-tools")
	count(msgs) == 0
}
