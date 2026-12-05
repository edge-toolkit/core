# Cross-file invariant, run with `--namespace cross` over conftest's `--combine` input.
package cross

import data.paths

# The `[tools]` table of the mise config at `path`.
mise_tools(path) := file.contents.tools if {
	some file in paths.files
	file.path == path
}

# A tool's pinned version, in either the string or the `{ version = ... }` form.
tool_version(spec) := spec if is_string(spec)

tool_version(spec) := spec.version if is_object(spec)

# A tool pinned in both config.windows.toml and config.zig.toml must pin the same version in each.
# Both envs load on Windows, where config.zig.toml wins, so a mismatch installs the zig pin while every path the
# Windows config builds from its own pin points at a directory that was never created:
#   error: linker `C:/i\github-mstorsjo-llvm-mingw\20261117\bin\clang.exe` not found
# observed at https://github.com/edge-toolkit/core/actions/runs/47484604263/job/145563215216.
deny contains msg if {
	some name, windows_spec in mise_tools(".mise/config.windows.toml")
	windows_version := tool_version(windows_spec)
	zig_version := tool_version(mise_tools(".mise/config.zig.toml")[name])
	windows_version != zig_version
	where := $".mise/config.windows.toml pins \"{name}\" at \"{windows_version}\""
	msg := $"{where} but .mise/config.zig.toml pins \"{zig_version}\"; bump both in lockstep"
}
