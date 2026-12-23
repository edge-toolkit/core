# Every ast-grep rule under config/ast-grep/rules is a gate, and its patterns name nothing they do not match.
# Run with `--combine --namespace ast_grep_rules` over that directory, so each rule file arrives as one
# `{path, contents}` entry, and a multi-document file's contents as the array of its rules.
#
# A `warning`, `info` or `hint` reads as advisory to whoever opens the rule or meets its finding in an editor, and
# `off` disables the rule while it still sits in the ruleset looking enforced. The checks live here rather than in
# ast-grep because an ast-grep scan never reports a finding in its own rule directory.

# METADATA
# custom:
#   meta: true
package ast_grep_rules

import data.paths

severity_msg := "%s: ast-grep rule %q has severity %q; every rule here is a gate, so it declares `severity: error`"

# Every rule in the input, paired with the file defining it.
rules contains [file.path, rule] if {
	some file in paths.files
	is_object(file.contents)
	rule := file.contents
}

rules contains [file.path, rule] if {
	some file in paths.files
	is_array(file.contents)
	some rule in file.contents
}

# A rule whose severity is anything but `error`, or is missing, is not a gate.
deny contains msg if {
	some [path, rule] in rules
	severity := object.get(rule, "severity", "<unset>")
	severity != "error"
	msg := sprintf(severity_msg, [path, object.get(rule, "id", "<no id>"), severity])
}

context_name_msg := concat("", [
	"%s: ast-grep rule %q names %q in the pattern context %q, which reads as though only that name matched; ",
	"the selector drops it, so write a metavariable such as `$NAME`",
])

# How a context declares a variable or a function under a literal name, captured by the group.
# A metavariable starts with `$`, so none of these matches one. The languages differ in what they call a declaration,
# so the first takes any of their keywords, with a type between the keyword and the name where there is one.
literal_declarations := [
	`\b(?:final|const|var|let|val|late|mut|static) (?:[$\w<>?]+ )?([A-Za-z_]\w*)\s*[=:;]`,
	`\b(?:fn|def|function|func|fun) ([A-Za-z_]\w*)\s*[(<]`,
	`^(?:[$\w<>?]+ )?([A-Za-z_]\w*)\([^)]*\)\s*(?:async\s*)?(?:\{|=>)`,
]

# Keywords that open a block after brackets as a function's name does, declaring nothing.
control_flow := {"catch", "for", "if", "switch", "while"}

# What the grammars call a node declaring a function or a variable, or a type holding them, whatever comes before it.
declaration_kind := concat("", [
	`(^|_)(function|method|constructor|variable|property|field|lexical|let|const|static|class|impl|trait|mod)`,
	`_(declaration|declarator|definition|signature|signature_item|item)$`,
])

# A selector for the declaration itself keeps its name in the pattern, where a literal one is meant.
selects_declaration(selector) if regex.match(declaration_kind, selector)

# A pattern's context must not give a literal name to something its selector drops.
deny contains msg if {
	some [path, rule] in rules
	walk(rule, [_, pattern])
	is_string(pattern.context)
	not selects_declaration(object.get(pattern, "selector", ""))
	some declaration in literal_declarations
	some [_, name] in regex.find_all_string_submatch_n(declaration, pattern.context, -1)
	not name in control_flow
	msg := sprintf(context_name_msg, [path, object.get(rule, "id", "<no id>"), name, pattern.context])
}
