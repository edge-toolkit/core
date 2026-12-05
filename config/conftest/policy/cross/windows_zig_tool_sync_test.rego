# Unit tests for the Windows and zig tool pin match, run by `conftest verify`.
#
# The real task only ever sees pins that already agree, which looks the same as a rule that never matches.
package cross_test

import data.cross

tool := "github:mstorsjo/llvm-mingw"

configs(windows_tools, zig_tools) := [
	{"path": ".mise/config.windows.toml", "contents": {"tools": windows_tools}},
	{"path": ".mise/config.zig.toml", "contents": {"tools": zig_tools}},
]

pin_mismatch(msgs) if {
	some msg in msgs
	contains(msg, "bump both in lockstep")
}

test_matching_pins_are_accepted if {
	msgs := cross.deny with input as configs({tool: {"version": "20261117"}}, {tool: {"version": "20261117"}})
	not pin_mismatch(msgs)
}

test_a_string_pin_matching_an_object_pin_is_accepted if {
	msgs := cross.deny with input as configs({tool: "20261117"}, {tool: {"version": "20261117"}})
	not pin_mismatch(msgs)
}

test_a_tool_in_only_one_config_is_accepted if {
	msgs := cross.deny with input as configs({tool: {"version": "20261117"}}, {"zig": "0.17.1"})
	not pin_mismatch(msgs)
}

test_differing_pins_are_flagged if {
	msgs := cross.deny with input as configs({tool: {"version": "20261117"}}, {tool: {"version": "20261006"}})
	some msg in msgs
	contains(msg, `pins "github:mstorsjo/llvm-mingw" at "20261117" but .mise/config.zig.toml pins "20261006"`)
}

test_differing_string_pins_are_flagged if {
	msgs := cross.deny with input as configs({tool: "20261117"}, {tool: "20261006"})
	pin_mismatch(msgs)
}
