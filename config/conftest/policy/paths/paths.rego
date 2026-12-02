# File paths for the conftest policies, spelled the same way on every OS.
#
# conftest reports each path with the native separator of the OS it runs on, so a Windows lane hands over
# `.github\workflows\x.yaml` where every rule is written against `.github/workflows/x.yaml`. A rule that matches on
# the raw path matches nothing there, and that fails open: the namespace reports clean on Windows while checking
# nothing. Every policy run with `--combine` therefore iterates `files` here rather than `input` itself, so no rule
# ever sees a backslash.
package paths

# A path with its separators turned into forward slashes.
normalised(path) := replace(path, "\\", "/")

# The files exactly as conftest hands them over, read here and nowhere else.
raw_files := input

# Every file of a `--combine` input, as conftest hands it over but with its path normalised.
files := [object.union(file, {"path": normalised(file.path)}) | some file in raw_files]

# The GitHub Actions triggers that take a `paths` filter.
filtered_triggers := ["pull_request", "pull_request_target", "push"]

# Whether a GitHub Actions `paths` filter takes in `path`.
#
# GitHub reads the globs in order and the last one matching the path decides: a plain glob takes it in, a `!` glob
# takes it out, and a later plain glob takes it in again.
filter_covers(filter, path) if {
	matching := [i | some i, pattern in filter; regex.match(filter_regex(trim_prefix(pattern, "!")), path)]
	count(matching) > 0
	not startswith(filter[max(matching)], "!")
}

# The regular expression matching what one glob of a GitHub Actions `paths` filter matches.
#
# GitHub's filter syntax is not a shell glob. `*` stays within a directory, `**` crosses them, and `**/` also matches
# no directory at all, so `docs/**/*.md` takes in `docs/README.md`. `?` makes the character before it optional and
# `+` repeats it, as they do in a regular expression, so both pass through; a shell glob reads `?` as any one
# character and `+` as itself. `[...]` is a character class in both. The rest of the regex syntax is escaped.
filter_regex(pattern) := $"^{regex_body}$" if {
	escaped := strings.replace_n(
		{".": `\.`, "(": `\(`, ")": `\)`, "{": `\{`, "}": `\}`, "^": `\^`, "$": `\$`, "|": `\|`},
		pattern,
	)
	any_dirs := replace(escaped, "**/", "\u0001")
	anything := replace(any_dirs, "**", "\u0002")
	within := replace(anything, "*", "[^/]*")
	regex_body := replace(replace(within, "\u0001", "(?:.*/)?"), "\u0002", ".*")
}
