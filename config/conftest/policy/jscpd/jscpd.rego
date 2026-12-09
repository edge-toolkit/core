# Ratchet on the jscpd duplication baseline, evaluated per file.
# Run with `--namespace jscpd`; the conftest-check-jscpd task feeds config/jscpd-baseline.json on its own, so
# `input` is that file's parsed contents directly rather than a --combine array.
#
# jscpd-check runs `--fail-on-new-clones` against that baseline, so a clone it does not record fails the build.
# Some new duplication is unavoidable, so the baseline grows; the count lives here as well, as a ceiling the
# baseline may not exceed, so that growth past it is a one-line diff a human sees and decides on.
#
# The ceiling carries a bounded slack so routine cleanups do not each demand a policy edit: the baseline may sit
# up to max_slack under it. Past that the policy fails too, which stops headroom accumulating into a cushion a
# later increase could hide under -- the failure there is not a problem, it is the prompt to bank the progress by
# lowering the ceiling.
#
# Lowering this number is ordinary work -- remove duplication, then bring it down. RAISING it lets more
# duplication in, so it is the operator's decision and needs their explicit sign-off.
#
# Either way the ceiling lands on a multiple of ceiling_step. A raise then makes room for several changes at once
# and comes seldom, at a moment picked for it, instead of creeping up by exactly what each change happened to add
# -- the pattern that makes one more raise look as routine as the last.

# METADATA
# custom:
#   meta: true
package jscpd

# Ceiling on the clone fingerprints recorded in config/jscpd-baseline.json.
# Lowered freely, raised only with the operator's sign-off. See the header for what raising it implies.
declared_clones := 360

# The ceiling is always a multiple of this.
ceiling_step := 10

# How far under the ceiling the baseline may sit before the ceiling has to be banked downward.
max_slack := 30

# Where declared_clones is set, named in each message that asks for it to move.
policy_file := "config/conftest/policy/jscpd/jscpd.rego"

# Module-scope sprintf templates, each on its own line so the source stays inside the line limit.
grew_msg := "the baseline has %d clones, over the %d declared -- raising declared_clones in %s needs operator sign-off"

slack_msg := "the baseline has %d clones, %d under the declared %d -- lower declared_clones in %s to bank the progress"

step_msg := "declared_clones is %d, which is not a multiple of %d -- the ceiling moves only in whole steps"

baseline_clones := count(object.keys(input.fingerprints))

deny contains msg if {
	baseline_clones > declared_clones
	msg := sprintf(grew_msg, [baseline_clones, declared_clones, policy_file])
}

# declared_clones may sit at most max_slack above the baseline, so progress gets banked.
deny contains msg if {
	slack := declared_clones - baseline_clones
	slack > max_slack
	msg := sprintf(slack_msg, [baseline_clones, slack, declared_clones, policy_file])
}

# declared_clones sits on a multiple of ceiling_step, whichever way it last moved.
deny contains msg if {
	declared_clones % ceiling_step != 0
	msg := sprintf(step_msg, [declared_clones, ceiling_step])
}
