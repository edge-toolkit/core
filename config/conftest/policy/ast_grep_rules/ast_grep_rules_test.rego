# Unit tests for the ast-grep rule policy, run by `conftest verify`.
package ast_grep_rules_test

import data.ast_grep_rules

rule(id, severity) := {"id": id, "language": "Rust", "severity": severity}

test_error_severity_passes if {
	count(ast_grep_rules.deny) == 0 with input as [{"path": "rules/a.yaml", "contents": rule("a", "error")}]
}

test_warning_severity_is_denied if {
	msgs := ast_grep_rules.deny with input as [{"path": "rules/a.yaml", "contents": rule("a", "warning")}]
	msgs == {sprintf(ast_grep_rules.severity_msg, ["rules/a.yaml", "a", "warning"])}
}

test_missing_severity_is_denied if {
	msgs := ast_grep_rules.deny with input as [{"path": "rules/a.yaml", "contents": {"id": "a", "language": "Rust"}}]
	count(msgs) == 1
	some msg in msgs
	contains(msg, "\"<unset>\"")
}

test_each_rule_of_a_multi_document_file_is_checked if {
	contents := [rule("a", "error"), rule("b", "off")]
	msgs := ast_grep_rules.deny with input as [{"path": "rules/ab.yaml", "contents": contents}]
	count(msgs) == 1
	some msg in msgs
	contains(msg, "\"b\" has severity \"off\"")
}

# The input for a rule whose pattern, nested as most are, has this context and selector.
patterned(context, selector) := [{"path": "rules/a.yaml", "contents": contents}] if {
	pattern := {"context": context, "selector": selector}
	contents := object.union(rule("a", "error"), {"rule": {"any": [{"has": {"pattern": pattern}}]}})
}

test_literal_name_the_selector_drops_is_denied if {
	context := "final at = now();"
	msgs := ast_grep_rules.deny with input as patterned(context, "call_expression")
	msgs == {sprintf(ast_grep_rules.context_name_msg, ["rules/a.yaml", "a", "at", context])}
}

test_every_form_of_literal_declaration_is_denied if {
	every context in [
		"final String at = now();",
		"let mut at = now();",
		"const at: u8 = 1;",
		"#[$ATTR] fn f() {}",
		"def f(): $BODY",
		"f() { $RESULT = 0; }",
		"void f() async { $RESULT = 0; }",
		"f() => $RESULT.exitCode;",
	] {
		count(ast_grep_rules.deny) == 1 with input as patterned(context, "call_expression")
	}
}

test_metavariable_names_pass if {
	every context in [
		"final $NAME = now();",
		"final String $NAME = now();",
		"let mut $NAME = now();",
		"#[$ATTR] fn $NAME() {}",
		"$NAME() { $RESULT = 0; }",
		"$NAME() => $RESULT.exitCode;",
	] {
		count(ast_grep_rules.deny) == 0 with input as patterned(context, "call_expression")
	}
}

test_context_declaring_nothing_passes if {
	every context in ["- $PATH", "if let $PAT = $VALUE {}", "let Some($X) = $VALUE;"] {
		count(ast_grep_rules.deny) == 0 with input as patterned(context, "flow_node")
	}
}

test_control_flow_is_not_a_declaration if {
	every context in ["if ($COND) {}", "if($COND) {}", "for($X in $XS) {}", "while($COND) {}", "switch($X) {}"] {
		count(ast_grep_rules.deny) == 0 with input as patterned(context, "block")
	}
}

test_literal_name_the_selector_keeps_passes if {
	every selector in [
		"function_item",
		"function_signature_item",
		"generator_function_declaration",
		"top_level_variable_declaration",
		"initialized_variable_declaration",
		"variable_declarator",
		"method_definition",
		"class_declaration",
	] {
		count(ast_grep_rules.deny) == 0 with input as patterned("fn main() {}", selector)
	}
}

test_literal_name_beside_an_attribute_or_condition_is_denied if {
	every selector in ["attribute_item", "let_condition"] {
		count(ast_grep_rules.deny) == 1 with input as patterned("fn main() {}", selector)
	}
}
