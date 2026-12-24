# Every Maven and Gradle build resolves from one server, a mirror of Maven Central, and never from Central itself.
# Run with `--namespace maven_repositories` over pom.xml and every tracked Gradle script, `--combine`d and parsed with
# `ignore`, which hands each file over as its lines; the `Original` field of each is the line's text.
#
# Central throttles CI runners by address, and the Gradle Plugin Portal redirects there for what it does not hold, so
# a build that can reach either fails on a throttled runner. Google's Maven repository, `google()`, is left alone: it
# holds the Android artifacts, which are on no mirror of Central. The init script that redirects the app's generated
# Android build is the one file that may name the portal, which it puts after the mirror.
#
# The scripts are read a line at a time, so a block is taken to run from the line opening it to the first line after
# that holding only its closing brace or tag at the opening line's indent, as every build here writes one, or to be
# that one line when the line closes it too.
package maven_repositories

import data.paths

# The calls that name Central, a retired copy of it, or the portal by default.
banned_calls := {"mavenCentral()", "jcenter()", "gradlePluginPortal()"}

# The ways a Gradle script, in Kotlin or Groovy, names a repository's URL.
# `maven("...")` and `maven(url = ...)` name one wherever they are.
maven_url_pattern := `\bmaven\(\s*(?:url\s*=\s*)?(?:uri\(\s*)?["']([^"']+)["']`

# `url = uri("...")`, `url = '...'`, Groovy's `url '...'` and `setUrl(...)` name one inside a `repositories` block.
# Elsewhere they are any other URL a script keeps.
block_url_patterns := [
	`\burl\s*(?:=\s*)?(?:uri\(\s*)?["']([^"']+)["']`,
	`\bsetUrl\(\s*(?:uri\(\s*)?["']([^"']+)["']`,
]

is_gradle(path) if endswith(path, ".gradle.kts")

is_gradle(path) if endswith(path, ".gradle")

is_settings(path) if regex.match(`(^|/)settings\.gradle(\.kts)?$`, path)

is_init_script(path) if endswith(path, ".init.gradle.kts")

is_pom(path) if regex.match(`(^|/)pom\.xml$`, path)

# The lines of a Gradle script that are code, by index, leaving out whole-line comments.
code_lines(file) := {i: line.Original |
	some i, line in file.contents
	not regex.match(`^\s*(//|/\*|\*)`, line.Original)
}

# The lines that open a block, by index: those matching `opening`, other than a comment.
block_starts(file, opening) := {start |
	some start, line in file.contents
	regex.match(opening, line.Original)
	not regex.match(`^\s*(//|/\*|\*|<!--)`, line.Original)
	not in_comment(file, start)
}

# The indices of the lines of the block a line matching `opening` starts, that line included, up to its `closing`.
block_lines(file, opening, closing) := {i |
	some start in block_starts(file, opening)
	some i in numbers.range(start, block_end(file, start, closing))
}

# The line closing the block opened at `start`: that line itself, when it closes the block too.
block_end(file, start, closing) := start if {
	closes_inline(file.contents[start].Original, closing)
} else := min(ends) if {
	ends := closing_lines(file, start, closing)
	count(ends) > 0
}

# The lines after `start` holding only `closing` at the opening line's indent, and perhaps a comment after it.
#
# A closing inside a comment closes nothing.
closing_lines(file, start, closing) := [end |
	indent := regex.find_n(`^\s*`, file.contents[start].Original, 1)[0]
	some end, after in file.contents
	end > start
	without_trailing_comment(after.Original) == $"{indent}{closing}"
	not in_comment(file, end)
]

without_trailing_comment(text) := trim_right(regex.replace(text, `\s*(//.*|/\*.*\*/\s*|<!--.*-->\s*)$`, ""), " \t")

# The blocks the policy reads, each as the files it is read in, the line opening it, and its closing.
read_blocks := [
	{"files": "gradle", "opening": `\brepositories\s*\{`, "closing": "}"},
	{"files": "settings", "opening": `^\s*pluginManagement\s*\{`, "closing": "}"},
	{"files": "pom", "opening": `^\s*<repositories>`, "closing": "</repositories>"},
	{"files": "pom", "opening": `^\s*<pluginRepositories>`, "closing": "</pluginRepositories>"},
]

read_by(path, "gradle") if is_gradle(path)

read_by(path, "settings") if is_settings(path)

read_by(path, "pom") if is_pom(path)

# A block whose end the policy cannot find would be read as empty, hiding whatever repository it names.
deny contains msg if {
	some file in paths.files
	some block in read_blocks
	read_by(file.path, block.files)
	some start in block_starts(file, block.opening)
	not closes_inline(file.contents[start].Original, block.closing)
	count(closing_lines(file, start, block.closing)) == 0
	msg := sprintf(
		"%s:%d: no line closes this block with %s at its own indent, so its repositories cannot be read",
		[file.path, start + 1, block.closing],
	)
}

# A line that opens a brace block and closes every brace it opens.
closes_inline(text, "}") if {
	opened := count(regex.find_n(`\{`, text, -1))
	opened > 0
	opened == count(regex.find_n(`\}`, text, -1))
}

# A line that opens a tag and closes it.
closes_inline(text, closing) if {
	closing != "}"
	contains(text, closing)
}

# Each repository URL a build names, with the file and line naming it.
repository_urls contains {"path": file.path, "line": i + 1, "url": match[1]} if {
	some file in paths.files
	is_gradle(file.path)
	some i, text in code_lines(file)
	some match in regex.find_all_string_submatch_n(maven_url_pattern, text, -1)
}

repository_urls contains {"path": file.path, "line": i + 1, "url": match[1]} if {
	some file in paths.files
	is_gradle(file.path)
	code := code_lines(file)
	some i in block_lines(file, `\brepositories\s*\{`, "}")
	some pattern in block_url_patterns
	some match in regex.find_all_string_submatch_n(pattern, code[i], -1)
}

# The init script holds the mirror in a value of its own, to redirect Central to as well as to name.
repository_urls contains {"path": file.path, "line": i + 1, "url": match[1]} if {
	some file in paths.files
	is_init_script(file.path)
	some i, text in code_lines(file)
	some match in regex.find_all_string_submatch_n(`\buri\(\s*"([^"]+)"`, text, -1)
}

# A POM's repositories, not its project, SCM, licence or other URLs.
repository_urls contains {"path": file.path, "line": i + 1, "url": match[1]} if {
	some file in paths.files
	is_pom(file.path)
	some section in ["repositories", "pluginRepositories"]
	some i in pom_section_lines(file, section)
	some match in regex.find_all_string_submatch_n(`<url>\s*([^<\s]+)\s*</url>`, pom_text(file, i), -1)
}

pom_section_lines(file, section) := block_lines(file, $`^\s*<{section}>`, $"</{section}>")

# A POM line's text with its XML comments taken out, which Maven ignores, as it does a line inside a comment.
pom_text(file, i) := without_comments(after_comment(file.contents[i].Original)) if {
	in_comment(file, i)
} else := without_comments(file.contents[i].Original)

without_comments(text) := regex.replace(without_comments_closed(text), `<!--.*$`, "")

# What follows the end of a comment begun on an earlier line, from its first `-->`, or nothing while it is still open.
after_comment(text) := regex.replace(text, `^.*?-->`, "") if {
	contains(text, "-->")
} else := ""

# A line that starts inside a comment an earlier line opened and no line since has closed.
#
# The lines are compared rather than ranged over, as `numbers.range` counts down when its start passes its end.
in_comment(file, i) if {
	some opened, line in file.contents
	opened < i
	contains(without_comments_closed(line.Original), "<!--")
	not closed_between(file, opened, i)
}

# The text with every comment that closes on the same line taken out.
without_comments_closed(text) := regex.replace(text, `<!--.*?-->`, "")

closed_between(file, opened, i) if {
	some between, line in file.contents
	between > opened
	between < i
	contains(line.Original, "-->")
}

servers contains entry.url if some entry in repository_urls

# A build names a repository URL that no other build names.
deny contains msg if {
	count(servers) > 1
	some entry in repository_urls
	others := [url | some url in servers; url != entry.url]
	msg := sprintf(
		"%s:%d: names the repository %s, but other builds name %v; every Maven and Gradle build resolves from one server",
		[entry.path, entry.line, entry.url, others],
	)
}

# Central, a retired copy of it, and the portal, which redirects to it.
central_hosts := `^https?://(repo\.maven\.apache\.org|repo1\.maven\.org|jcenter\.bintray\.com|plugins\.gradle\.org)/`

# Central, or a host that redirects to it, named outright.
deny contains msg if {
	some entry in repository_urls
	regex.match(central_hosts, entry.url)
	msg := sprintf(
		"%s:%d: names %s; resolve from the Central mirror the other builds name instead",
		[entry.path, entry.line, entry.url],
	)
}

# Central, a retired copy of it, or the portal, named by the call Gradle offers for it.
deny contains msg if {
	some file in paths.files
	is_gradle(file.path)
	some i, text in code_lines(file)
	some call in banned_calls
	contains(text, call)
	not allowed_call(file, i, call)
	msg := sprintf("%s:%d: calls %s; name the Central mirror with maven(...) instead", [file.path, i + 1, call])
}

# The init script may name the portal, once it has named the mirror, which Gradle then asks first.
allowed_call(file, i, "gradlePluginPortal()") if {
	is_init_script(file.path)
	some before, text in code_lines(file)
	before < i
	regex.match(`\bmaven\(`, text)
}

# A Gradle build whose settings name no plugin repository resolves its plugins from the portal by default.
deny contains msg if {
	some file in paths.files
	is_settings(file.path)
	not names_a_plugin_repository(file)
	msg := $"{file.path}: names no plugin repository, so Gradle resolves plugins from the portal; name the mirror"
}

# A repository URL inside the settings' `pluginManagement` block; one for dependencies leaves plugins on the portal.
names_a_plugin_repository(file) if {
	some i in block_lines(file, `^\s*pluginManagement\s*\{`, "}")
	some entry in repository_urls
	entry.path == file.path
	entry.line == i + 1
}

# A POM that does not replace Central, by its id `central`, still asks Central for whatever its own repositories lack.
deny contains msg if {
	some file in paths.files
	is_pom(file.path)
	some section in ["repositories", "pluginRepositories"]
	not replaces_central(file, section)
	msg := $"{file.path}: its <{section}> does not replace `central` with the mirror; Maven asks Central by default"
}

replaces_central(file, section) if {
	some i in pom_section_lines(file, section)
	contains(pom_text(file, i), "<id>central</id>")
}
