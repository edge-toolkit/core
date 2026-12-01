# Cross-file check: every input passed to a LOCAL composite action must be one that the action declares.
# Run with `--namespace gha_uses` over the workflow YAML plus every .github/actions/*/action.yaml, combined
# (--combine) so a single evaluation resolves each `uses: $/.github/actions/<name>` against that action's `inputs:`.
# GitHub Actions only emits a *warning* -- never an error -- when a caller passes a `with:` key the target action
# does not declare, so a typo'd input name silently defaults to "" and the intended value is dropped. (Concrete
# regression: install-mise-tools passed `install-action:` to install-mise, whose input is `install-action-tools`,
# so co-installed tools like cargo-llvm-cov silently never installed and the coverage job failed with
# `no such command: llvm-cov`.) This promotes that class of typo to a hard failure.
package gha_uses

import data.paths

# action dir name -> set of declared input keys, one entry per parsed .github/actions/<name>/action.yaml.
declared_inputs[name] := names if {
	some file in paths.files
	parts := split(file.path, "/")
	n := count(parts)
	parts[n - 1] == "action.yaml"
	name := parts[n - 2]
	names := object.keys(object.get(file.contents, "inputs", {}))
}

# {path, step} for every step in a workflow job (jobs.<id>.steps[]) ...
caller_steps contains entry if {
	some file in paths.files
	some job in file.contents.jobs
	some step in job.steps
	entry := {"path": file.path, "step": step}
}

# ... and every step in a composite action's runs block (runs.steps[]).
caller_steps contains entry if {
	some file in paths.files
	some step in file.contents.runs.steps
	entry := {"path": file.path, "step": step}
}

# A step must not pass an input that the local action it calls does not declare.
deny contains msg if {
	some entry in caller_steps
	step := entry.step
	startswith(step.uses, "$/.github/actions/")
	name := trim_prefix(step.uses, "$/.github/actions/")
	declared := declared_inputs[name]
	some key, _ in step.with
	not declared[key]
	msg := sprintf(
		"%s: step passes input %q to local action %q, which declares no such input (GHA only warns -- treat as error)",
		[entry.path, key, name],
	)
}

# The prefixes a `uses:` value naming a local action starts with.
local_action_prefixes := ["$/.github/actions/", "./.github/actions/"]

# The local action a `uses:` value names, by its directory under .github/actions.
local_action(uses) := name if {
	some prefix in local_action_prefixes
	startswith(uses, prefix)
	name := trim_suffix(trim_prefix(uses, prefix), "/")
}

# Every value `runner.os` takes, and the one each runner label's prefix stands for.
runner_oses := {"Linux", "Windows", "macOS"}

runner_label_os := {"ubuntu-": "Linux", "windows-": "Windows", "macos-": "macOS"}

# The OSes a job can run on: the one its `runs-on` label names, or any when the label is an expression or unknown.
job_oses(job) := {os} if {
	label := object.get(job, "runs-on", "")
	is_string(label)
	some prefix, os in runner_label_os
	startswith(label, prefix)
} else := runner_oses

# The OS a step runs on alone, lower-cased, when its whole `if:` is `runner.os == '<os>'`.
# GitHub compares strings in an expression ignoring case, so `'windows'` is as good as `'Windows'`.
step_os(step) := lower(match[1]) if {
	condition := object.get(step, "if", "")
	is_string(condition)
	match := regex.find_all_string_submatch_n(`^\s*runner\.os\s*==\s*'(\w+)'\s*$`, condition, 1)[0]
}

# Whether `step` runs on any of `oses`: always, unless its `if:` names an OS outside them.
runs_on_any(step, _) if not step_os(step)

runs_on_any(step, oses) if {
	some os in oses
	lower(os) == step_os(step)
}

# The local actions the steps of `steps` run on any of `oses`.
calls_on(steps, oses) := {local_action(step.uses) | some step in steps; runs_on_any(step, oses)}

# action name -> the local actions its own steps run on any of `oses`, for every .github/actions/<name>/action.yaml.
action_calls_on(oses) := {name: calls_on(object.get(file.contents, ["runs", "steps"], []), oses) |
	some file in paths.files
	parts := split(file.path, "/")
	parts[count(parts) - 1] == "action.yaml"
	name := parts[count(parts) - 2]
}

# {path, oses, called} for every workflow job: the OSes it runs on, and the local actions its steps run there.
workflow_jobs contains {"path": file.path, "oses": oses, "called": calls_on(object.get(job, "steps", []), oses)} if {
	some file in paths.files
	startswith(file.path, ".github/workflows/")
	some job in file.contents.jobs
	oses := job_oses(job)
}

# Whether `filter` takes in the whole directory of the local action `name`.
#
# That is its action.yaml and any other file beside it, such as a script one of its steps runs, which a filter naming
# action.yaml alone would leave out. The policy sees only the YAML, so it probes a name of each kind an action keeps
# beside it -- a script in every language a step can run, a data file, one in a subdirectory -- which also catches a
# later `!` glob that takes out one kind, such as `!.github/actions/<name>/*.sh`.
action_probes := [
	"action.yaml",
	"probe",
	"probe.sh",
	"probe.ps1",
	"probe.cmd",
	"probe.bat",
	"probe.py",
	"probe.js",
	"probe.mjs",
	"probe.ts",
	"probe.json",
	"probe.toml",
	"probe.yaml",
	"probe/probe",
]

covers_action(filter, name) if {
	every file in action_probes {
		paths.filter_covers(filter, $".github/actions/{name}/{file}")
	}
}

# A workflow's `paths` filter must cover every local action it runs, directly or through another local action.
#
# `.github/actions/<name>/**` covers one, as does any glob taking in that action's files. An edit to an action changes
# what the workflow does as surely as an edit to the workflow, so a filter leaving it out lets the change ship without
# the workflow running on it. A step whose `if:` is `runner.os == '<os>'` runs only on a job that can be on that OS,
# so docker-linux, all on Ubuntu, need not cover the Windows action free-disk-space runs on Windows alone.
deny contains msg if {
	some file in paths.files
	some trigger in paths.filtered_triggers
	filter := file.contents.on[trigger].paths
	is_array(filter)
	some job in workflow_jobs
	job.path == file.path
	some name in graph.reachable(action_calls_on(job.oses), job.called)
	not covers_action(filter, name)
	msg := sprintf(
		"%s: `on.%s.paths` must cover the local action %q it runs (`.github/actions/%s/**`), so edits to it re-run",
		[file.path, trigger, name, name],
	)
}

# A workflow's hard-coded Windows tool paths must sit under the install root install-mise exports.
# A job's `defaults.run.shell` is resolved before any step runs, so it cannot read MISE_INSTALLS_DIR and has
# to spell the root out; nothing then stops the two drifting apart. When they do, the runner cannot find the
# shell and every step of the job dies at once on `Second path fragment must not be a drive or UNC name`,
# which names neither mise nor the path at fault -- so this pins the literal to the exported value.
mise_installs_dir := dir if {
	some file in paths.files
	endswith(file.path, "install-mise/action.yaml")
	some step in file.contents.runs.steps
	some m in regex.find_all_string_submatch_n(`MISE_INSTALLS_DIR=([^'"\s]+)`, step.run, -1)
	dir := m[1]
}

# Every workflow string naming a mise-installed Windows tool, keyed on the install dir of the shell we pin.
windows_tool_path contains entry if {
	some file in paths.files
	endswith(file.path, ".yaml")
	walk(file.contents, [_, value])
	is_string(value)
	contains(value, "http-busybox")
	entry := {"path": file.path, "value": value}
}

# Matched with `contains` rather than `startswith`, since the root need not begin the string.
# Two of the three sites wrap the path in a `${{ ... }}` per-OS ternary, so the root sits mid-string.
# Requiring it immediately before the tool dir is the actual invariant either way.
deny contains msg if {
	some entry in windows_tool_path
	not contains(entry.value, $"{mise_installs_dir}\\http-busybox")
	msg := sprintf(
		"%s: the http-busybox path must sit under the MISE_INSTALLS_DIR install-mise exports (%q)",
		[entry.path, mise_installs_dir],
	)
}
