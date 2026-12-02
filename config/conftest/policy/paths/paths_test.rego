# Unit tests for the shared path normalisation, run by `conftest verify`.
#
# A normaliser that stopped normalising would leave every policy built on it checking nothing on Windows while
# every other lane stays green, so the Windows spelling is the input that matters here.
package paths_test

import data.paths

test_backslashes_become_forward_slashes if {
	paths.normalised(`.github\workflows\check.yaml`) == ".github/workflows/check.yaml"
}

test_a_forward_slash_path_is_unchanged if {
	paths.normalised(".mise/config.toml") == ".mise/config.toml"
}

test_files_normalise_the_path_and_keep_the_contents if {
	files := paths.files with input as [{"path": `.mise\config.toml`, "contents": {"tools": {}}}]
	files == [{"path": ".mise/config.toml", "contents": {"tools": {}}}]
}

test_files_keep_every_file_in_order if {
	files := paths.files with input as [{"path": "b", "contents": 1}, {"path": `a\b`, "contents": 2}]
	[f.path | some f in files] == ["b", "a/b"]
}

test_a_filter_covers_a_path_its_globs_take_in if {
	paths.filter_covers([".github/workflows/probe.yaml"], ".github/workflows/probe.yaml")
	paths.filter_covers([".github/**"], ".github/actions/a/action.yaml")
	paths.filter_covers(["src/**", ".github/workflows/*.yaml"], ".github/workflows/probe.yaml")
}

test_a_filter_does_not_cover_a_path_no_glob_takes_in_or_a_negated_one_takes_out if {
	not paths.filter_covers([".github/*"], ".github/actions/a/action.yaml")
	not paths.filter_covers(["src/**"], ".github/workflows/probe.yaml")
	not paths.filter_covers([".github/**", "!.github/actions/**"], ".github/actions/a/action.yaml")
	not paths.filter_covers(["!.github/**"], ".github/workflows/probe.yaml")
}

test_a_double_star_slash_also_matches_no_directory if {
	paths.filter_covers(["docs/**/*.md"], "docs/README.md")
	paths.filter_covers(["docs/**/*.md"], "docs/a/b/README.md")
	not paths.filter_covers(["docs/*.md"], "docs/a/README.md")
}

test_a_question_mark_makes_the_character_before_it_optional if {
	paths.filter_covers(["docs/readmes?.md"], "docs/readme.md")
	paths.filter_covers(["docs/readmes?.md"], "docs/readmes.md")
	not paths.filter_covers(["docs/readmes?.md"], "docs/readmesx.md")
}

test_a_plus_repeats_the_character_before_it if {
	paths.filter_covers([".github/workflows/probe+.yaml"], ".github/workflows/probeee.yaml")
	not paths.filter_covers([".github/**", "!.github/workflows/probe+.yaml"], ".github/workflows/probe.yaml")
}

test_regex_syntax_outside_the_filter_syntax_is_literal if {
	paths.filter_covers(["a.(b)|c"], "a.(b)|c")
	not paths.filter_covers(["a.b"], "axb")
}

test_the_last_glob_matching_a_path_decides_whether_it_is_covered if {
	probe := ".github/workflows/probe.yaml"
	paths.filter_covers([".github/**", "!.github/workflows/**", probe], probe)
	not paths.filter_covers([probe, "!.github/workflows/**"], probe)
}
