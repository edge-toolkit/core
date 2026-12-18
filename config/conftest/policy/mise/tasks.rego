# The rules for a .mise/config*.toml task: its `run` body, its description and its `usage` args.
# It shares `package mise`, and so `is_mise` from the policy beside it, and runs in the same `--namespace mise`
# evaluation over the same `--combine` input.
package mise

import data.paths

# A task `run` must be a string, not an array.
# The TOML formatter keeps arrays sorted, so it would re-sort the commands of an array form and scramble the sequence.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_array(task.run)
	msg := sprintf("%s: task %q run must be a string, not an array", [file.path, name])
}

# A multiline `run` must use `shell = "{{ vars.task_shell }}"`.
# This makes a failing command fail the task instead of being masked. The xtrace variant (`task_shell_trace`) is
# also accepted: it prints every command as it runs, used on the Windows OS-specific preinstall where full transcripts
# matter for diagnosing busybox-ash + path-mangling failures. `task_shell_plain` is deliberately absent -- it carries
# no `-e`, which is exactly the masking this rule exists to prevent. Conftest reads the TOML unrendered, so these are
# the literal template strings rather than the shell command lines they expand to.
allowed_run_shells := {"{{ vars.task_shell }}", "{{ vars.task_shell_trace }}"}

deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.run)
	contains(task.run, "\n")

	# Read `shell` through object.get rather than naming it directly.
	# `in` is a builtin, so OPA hoists its operands out of the negation and has to ground them first: a task
	# with no `shell` key at all made that hoist fail, which failed the whole body and let the commonest
	# mistake -- forgetting the key outright -- through while a wrong value was still caught.
	not object.get(task, "shell", "") in allowed_run_shells
	msg := sprintf(
		"%s: task %q has a multiline run; set shell = \"{{ vars.task_shell }}\" (or task_shell_trace for xtrace)",
		[file.path, name],
	)
}

# Task descriptions must be single-line.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.description)
	contains(task.description, "\n")
	msg := sprintf("%s: task %q description must be a single line", [file.path, name])
}

# `compgen` is a bash builtin that busybox-w32 ash (Nano Server's shell) does not provide.
# A task using it fails on Nano with the literal error `<compgen>: not found` (verified in the build-rp-native task).
# The whole run body is checked, comments included. config.maint.toml is exempt: maintainer-only, never runs on Nano.
# POSIX-portable alternatives are `[ -e "$prefix/bin/foo" ] || [ -e "$prefix/bin/foo.exe" ]` for an existence check
# and `for f in "$prefix/bin/foo"*` to walk a literal glob (no match leaves the literal as the loop var).
deny contains msg if {
	some file in paths.files
	is_mise(file)
	file.path != ".mise/config.maint.toml"
	some name, task in file.contents.tasks
	is_string(task.run)
	regex.match(`\bcompgen\b`, task.run)
	msg := sprintf(
		"%s: task %q uses `compgen`, which is bash-only -- busybox ash (Nano) errors `compgen: not found`",
		[file.path, name],
	)
}

# A task `run` must not embed version-like text (an `X.Y.Z` literal), comments included.
# A version baked into a run body silently goes stale when the pin it mirrors is bumped, and version_drift checks
# only [vars]/[env] values. Keep it in a [vars] entry beside the [tools] pin and template it in with
# `{{ vars.<name> }}`. config.maint.toml is exempt: its maintainer-only tasks probe specific upstream versions.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	file.path != ".mise/config.maint.toml"
	some name, task in file.contents.tasks
	is_string(task.run)
	some m in regex.find_all_string_submatch_n(`[0-9]+\.[0-9]+\.[0-9]+`, task.run, -1)
	msg := sprintf(
		"%s: task %q run embeds version-like text %q -- move it into a [vars] entry beside the pin it tracks",
		[file.path, name, m[0]],
	)
}

# A nested `mise run`, capturing the first word after `run`.
# `-E <env>` comes before `run`, as the maintainer tasks need it, and so must not hide a nested run, in any of the
# spellings mise takes: `-E maint`, `-Emaint`, `-E=maint`, `--env maint` and `--env=maint`.
nested_run_pattern := `\bmise(?:\s+(?:--env(?:=|\s+)|-E(?:=|\s*))\S+)*\s+run\s+(\S+)`

# A `*-all` task's nested `mise run` must pass `--continue-on-error` as its first argument.
# A `*-all` task reaches its subtasks through a nested `mise run`, and the flag on the outer run never reaches the
# inner one, so without it the first failing subtask kills every sibling still running: `mise run --continue-on-error
# check-all` reported 41 of 92 checks and read as a near-green run. The inner run still fails if any subtask did.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	endswith(name, "-all")
	is_string(task.run)

	some m in regex.find_all_string_submatch_n(nested_run_pattern, task.run, -1)
	m[1] != "--continue-on-error"
	msg := sprintf(
		"%s: task %q runs `mise run %s` without `--continue-on-error`, so one failure kills the rest",
		[file.path, name, m[1]],
	)
}

# Linux + macOS preinstall MUST read its prerequisite package list from the Dockerfile.
# The Dockerfile's ARGs are the single source of truth, which a hardcoded check would silently drift from, so the
# preinstall body must name the ARGs it parses. macOS follows the apt naming: COMMON_PACKAGES + APT_PACKAGES. Linux
# checks apt and dnf hosts from [bootstrap.packages], which the dockerfile policy holds to these same ARGs; only its
# Azure Linux / openSUSE arm still parses the file, with the RPM-family list.
required_package_args := {
	".mise/config.linux.toml": {"COMMON_PACKAGES", "DNF_PACKAGES"},
	".mise/config.macos.toml": {"APT_PACKAGES", "COMMON_PACKAGES"},
}

# Each OS's preinstall task must read its package lists from the Dockerfile ARGs.
deny contains msg if {
	some file in paths.files
	some required in required_package_args[file.path]
	task := file.contents.tasks.preinstall
	not contains(task.run, required)
	msg := sprintf(
		"%s: tasks.preinstall.run must reference %s (Dockerfile is the single source of truth)",
		[file.path, required],
	)
}

# Every arg or flag a task declares in its `usage` spec must be read by its `run` body.
#
# mise validates the CALLER's arguments against the spec -- an unknown arg or a missing required one is rejected up
# front -- but nothing checks the other side, so a task can declare an arg, accept it happily, and then ignore it.
# `parfit-fmt` did exactly that for months: it declared `arg "[file]..."` and guarded on a name that was not set, so
# every invocation took the no-arguments branch and reflowed every tracked Rust file instead of the ones it was
# handed. Nothing failed; the blast radius was just silently the whole repo.
#
# The variable mise exports is `usage_` plus the declared name lowercased with `-` turned into `_`, so `--dry-run`
# arrives as `$usage_dry_run`. Matching on the name alone (rather than the whole `${...}` form) keeps this true for
# a body that reads `$usage_out`, `"$usage_out"` or `${usage_out:?...}` alike.
#
# Measured rather than assumed, because mise exports a different spelling on each platform.
# An `env` dump from inside a task body on mise 2026.9.1 macos-arm64 lists the lowercase names and nothing else: an
# arg declared `<report>` arrives as `usage_report`, with no `USAGE_REPORT` present at all. The same dump on mise
# 2026.11.13 windows-x64 lists `USAGE_REPORT` and nothing lowercase, and the shell running a body there resolves a
# name case-sensitively, so neither spelling reaches an argument on both platforms as mise leaves it.
# `.mise/task-shell.sh` copies the Windows names down to the lowercase ones before the body runs, which makes
# lowercase the spelling a body can rely on everywhere, and therefore the only one this rule accepts.
usage_vars(spec) := vars if {
	declarations := array.concat(
		regex.find_all_string_submatch_n(`arg\s+"[<\[]([A-Za-z0-9_-]+)`, spec, -1),
		regex.find_all_string_submatch_n(`flag\s+"--([A-Za-z0-9_-]+)`, spec, -1),
	)
	vars := {var |
		some declaration in declarations
		var := sprintf("usage_%s", [lower(replace(declaration[1], "-", "_"))])
	}
}

# Every usage arg a task declares must be read by its run body.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.usage)
	is_string(task.run)
	some var in usage_vars(task.usage)

	# The whole name, so reading `$usage_files` does not count as reading a declared `$usage_file`.
	# `\x7B` is the brace of `${usage_file}`, spelled so the template does not read it as an interpolation.
	not regex.match($`\$\x7B?{var}([^A-Za-z0-9_]|$)`, task.run)
	msg := sprintf("%s: task %q declares a usage arg its run never reads as $%s", [file.path, name, var])
}

# The uppercase spelling is a no-op everywhere except Windows, so it is rejected on sight.
#
# Called out separately from the rule above so the message names the actual mistake rather than reporting the arg as
# unused. Unguarded it is an unset variable, which the task shell's `set -u` turns into an immediate failure; behind
# a `${...:-}` guard it is worse, because the task then runs to completion having silently taken the "no argument
# given" branch. Flagged wherever it appears, including in a body whose declared args are read correctly elsewhere,
# so the two spellings never get mixed within one task.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.run)
	regex.match(`\$\{?USAGE_[A-Z]`, task.run)
	msg := sprintf("%s: task %q reads $USAGE_* -- mise exports usage args lowercased, as $usage_*", [file.path, name])
}
