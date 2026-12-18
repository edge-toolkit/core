# Unit tests for the task rules of the mise policy, run by `conftest verify`.
# The regex rules here all fail open, so a broken pattern reads exactly like a clean config in a run over files that
# already comply. They share `package mise_test`, and so its `config`, `task` and `reports` helpers.
package mise_test

import data.mise

# `compgen` is matched on word boundaries, so a longer word that merely contains it is not the bash builtin.
test_compgen_inside_a_longer_word_is_not_the_builtin if {
	msgs := mise.deny with input as config(".mise/config.toml", task("probe", {"run": "echo recompgenerate"}))
	count(msgs) == 0
}

# The maintainer-only config never runs on Nano Server, so it is exempt by path.
test_maint_config_may_use_compgen if {
	msgs := mise.deny with input as config(".mise/config.maint.toml", task("probe", {"run": "compgen -c"}))
	count(msgs) == 0
}

# A version baked into a run body goes stale silently, because the drift check only reads [vars]/[env].
test_version_literal_in_a_run_body_is_flagged if {
	msgs := mise.deny with input as config(".mise/config.toml", task("fetch", {"run": "curl -O host/v1.2.3/x"}))
	reports(msgs, "embeds version-like text")
}

test_two_part_number_in_a_run_body_is_not_a_version if {
	msgs := mise.deny with input as config(".mise/config.toml", task("fetch", {"run": "curl -O host/v1.2/x"}))
	count(msgs) == 0
}

test_maint_config_may_name_versions_in_a_run_body if {
	msgs := mise.deny with input as config(".mise/config.maint.toml", task("pub", {"run": "gh release view v1.2.3"}))
	count(msgs) == 0
}

# A multiline run needs the strict shell, or a failing command in the middle is masked.
test_multiline_run_without_the_strict_shell_is_flagged if {
	msgs := mise.deny with input as config(".mise/config.toml", task("build", {"run": "cd x\nmake"}))
	reports(msgs, "multiline run")
}

test_multiline_run_with_the_strict_shell_is_accepted if {
	body := {"run": "cd x\nmake", "shell": "{{ vars.task_shell }}"}
	msgs := mise.deny with input as config(".mise/config.toml", task("build", body))
	count(msgs) == 0
}

# Without the flag on the nested run, the first failing subtask of a `*-all` task kills its siblings.
test_all_task_nested_run_without_continue_on_error_is_flagged if {
	body := {"run": "MISE_ENV=\"$ALL_LANGS\" mise run probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	reports(msgs, "without `--continue-on-error`")
}

# After the task name, the flag is handed to the task as an argument, so mise never reads it.
test_all_task_flag_after_the_task_name_is_flagged if {
	body := {"run": "mise run probe --continue-on-error"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	reports(msgs, "without `--continue-on-error`")
}

test_all_task_nested_run_after_an_env_is_flagged if {
	body := {"run": "mise -E maint run probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	reports(msgs, "runs `mise run probe` without")
}

test_all_task_nested_run_after_an_equals_env_is_flagged if {
	body := {"run": "mise --env=maint run probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	reports(msgs, "runs `mise run probe` without")
}

test_all_task_nested_run_after_a_joined_short_env_is_flagged if {
	body := {"run": "mise -Emaint run probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	reports(msgs, "runs `mise run probe` without")
}

test_all_task_nested_run_after_an_equals_env_with_the_flag_passes if {
	body := {"run": "mise --env=maint run --continue-on-error probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	count(msgs) == 0
}

test_all_task_nested_run_after_an_env_with_the_flag_passes if {
	body := {"run": "mise --env maint run --continue-on-error probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	count(msgs) == 0
}

test_all_task_nested_run_with_continue_on_error_passes if {
	body := {"run": "MISE_ENV=\"$ALL_LANGS\" mise run --continue-on-error probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	count(msgs) == 0
}

test_all_task_without_a_nested_run_passes if {
	body := {"run": "MISE_ENV=\"$ALL_LANGS\" mise exec -- probe"}
	msgs := mise.deny with input as config(".mise/config.toml", task("probe-all", body))
	count(msgs) == 0
}

test_nested_run_in_a_task_not_named_all_is_ignored if {
	msgs := mise.deny with input as config(".mise/config.toml", task("probe", {"run": "mise run probe"}))
	count(msgs) == 0
}

# A declared arg the body never reads is the parfit-fmt failure mode: accepted, then silently ignored.
test_declared_arg_must_be_read_by_the_body if {
	body := {"usage": `arg "[file]..." var=#true`, "run": "git ls-files '*.rs' | xargs -r parfit"}
	msgs := mise.deny with input as config(".mise/config.toml", task("parfit-fmt", body))
	reports(msgs, "declares a usage arg its run never reads as $usage_file")
}

test_declared_arg_that_is_read_is_accepted if {
	body := {"usage": `arg "[file]..." var=#true`, "run": `echo "$usage_file" | xargs -r parfit`}
	msgs := mise.deny with input as config(".mise/config.toml", task("parfit-fmt", body))
	count(msgs) == 0
}

test_declared_arg_read_braced_at_the_end_is_accepted if {
	body := {"usage": `arg "[file]..." var=#true`, "run": `parfit ${usage_file}`}
	msgs := mise.deny with input as config(".mise/config.toml", task("parfit-fmt", body))
	count(msgs) == 0
}

# A longer name that only starts with the declared one is another variable, and leaves the arg unread.
test_a_longer_variable_does_not_read_the_declared_arg if {
	body := {"usage": `arg "[file]..." var=#true`, "run": `echo "$usage_files" | xargs -r parfit`}
	msgs := mise.deny with input as config(".mise/config.toml", task("parfit-fmt", body))
	reports(msgs, "declares a usage arg its run never reads as $usage_file")
}

# A required arg is declared `<name>` rather than `[name]`, and reaches the body under the same rule.
test_required_arg_is_checked_too if {
	body := {"usage": `arg "<package>" help="Workspace package"`, "run": "cargo clippy -p \"$USAGE_PACKAGE\""}
	msgs := mise.deny with input as config(".mise/config.toml", task("clippy-pkg", body))
	reports(msgs, "declares a usage arg its run never reads as $usage_package")
}

# A flag's dashes become underscores, so `--dry-run` has to be read as `$usage_dry_run`.
test_flag_dashes_become_underscores if {
	body := {"usage": `flag "--dry-run" help="Print the plan"`, "run": "echo \"${usage_dry_run:-}\""}
	msgs := mise.deny with input as config(".mise/config.toml", task("release", body))
	count(msgs) == 0
}

test_flag_that_is_never_read_is_denied if {
	body := {"usage": `flag "--execute" help="Actually publish"`, "run": "cargo release"}
	msgs := mise.deny with input as config(".mise/config.toml", task("publish", body))
	reports(msgs, "declares a usage arg its run never reads as $usage_execute")
}

# The uppercase spelling is reported on its own terms, so the message names the mistake rather than the symptom.
test_uppercase_usage_variable_is_denied if {
	body := {"run": "out=\"${USAGE_OUT:?output directory required}\""}
	msgs := mise.deny with input as config(".mise/config.toml", task("oci", body))
	reports(msgs, "reads $USAGE_* -- mise exports usage args lowercased")
}

test_lowercase_usage_variable_is_not_denied if {
	body := {"run": "out=\"${usage_out:?output directory required}\""}
	msgs := mise.deny with input as config(".mise/config.toml", task("oci", body))
	count(msgs) == 0
}

# A task with no usage spec at all is none of this rule's business.
test_a_task_without_a_usage_spec_is_ignored if {
	msgs := mise.deny with input as config(".mise/config.toml", task("plain", {"run": "cargo build"}))
	count(msgs) == 0
}
