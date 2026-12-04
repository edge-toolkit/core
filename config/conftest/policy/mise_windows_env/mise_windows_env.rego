# .mise policy for the Windows target envs.
# Evaluated over conftest's `--combine` input; run with `--namespace mise_windows_env`.
package mise_windows_env

import data.paths

# The target envs that build for a Windows target, loaded with MISE_ENV only on a Windows host.
windows_target_envs := {".mise/config.mingw.toml", ".mise/config.msvc.toml"}

# A Windows target env declares a tool, or an entry of a tool array, without `os = ["windows"]`.
# mise resolves a tool for every `lockfile_platforms` entry whichever file declares it, so a tool that exists only for
# Windows fails the install unless the scope says so:
#   mise ERROR failed to resolve conda:m2-coreutils for linux-arm64: failed to solve m2-coreutils for linux-arm64
# observed with mise 2026.12.0 at https://github.com/edge-toolkit/core/actions/runs/47229391743/job/144692156022.
# The scope is required on every tool rather than only on those that fail, so a tool added later is covered before
# anyone finds out whether it builds for the other platforms.
deny contains msg if {
	some file in paths.files
	file.path in windows_target_envs
	some name, spec in file.contents.tools
	some entry in tool_entries(spec)
	not windows_scoped(entry)
	msg := sprintf("%s: tool %q must set os = [\"windows\"], since this env runs only on Windows", [file.path, name])
}

# A tool's specs: the entries of a `[[tools.<name>]]` array, or the one spec otherwise.
tool_entries(spec) := spec if is_array(spec)

tool_entries(spec) := [spec] if not is_array(spec)

windows_scoped(entry) if {
	is_object(entry)
	entry.os == ["windows"]
}
