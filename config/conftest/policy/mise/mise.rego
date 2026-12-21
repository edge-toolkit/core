# .mise/config*.toml policy: the rules for its [tools], [vars] and [env].
# Run over conftest's `--combine` input (an array of {path, contents}) with `--namespace mise`. The task rules share
# the package from the policy beside it.
package mise

import data.paths

is_mise(file) if startswith(file.path, ".mise/config")

# `cargo:` tools may build from source; prefer a prebuilt backend.
# Allowed only when either (a) allowlisted by name below -- cargo-binstall fetches a prebuilt there (e.g. a
# cargo-quickinstall release, routed via an `install_env` CARGO_BUILD_TARGET override), or the tool has no prebuilt
# anywhere and genuinely source-builds; or (b) it is os-scoped to second-tier platforms (linux/arm64, macos/x64),
# whose prebuilt assets release authors often skip. A first-tier platform (linux/x64, macos/arm64, windows) must
# always have a prebuilt; source-builds there are a slow surprise on the critical path.
#
# config.maint.toml is exempted: it's only loaded with MISE_ENV=maint by a maintainer running one-off publish tasks,
# not by CI. A slow cargo-source install on a workstation when refreshing the HF mirror is fine.
second_tier_platform := {"linux/arm64", "macos/x64"}

# cargo:action-validator has no aqua/github Windows build, so config.windows.toml installs it via cargo.
# cargo-binstall fetches its cargo-quickinstall x86_64-pc-windows-msvc prebuilt via the msvc install_env: no build.
allowed_cargo_no_prebuilt := {
	"cargo:action-validator",
	"cargo:cargo-expand",
	"cargo:dart-typegen",
	"cargo:kani-verifier",
	"cargo:open",
	"cargo:wasm-opt",
}

cargo_scoped_to_second_tier(spec) if {
	is_object(spec)
	count(spec.os) > 0
	every p in spec.os {
		second_tier_platform[p]
	}
}

# A `cargo:` tool must not build from source unless allowlisted or os-scoped to a second-tier platform.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	not file.path == ".mise/config.maint.toml"
	some name, spec in file.contents.tools
	startswith(name, "cargo:")
	not allowed_cargo_no_prebuilt[name]
	not cargo_scoped_to_second_tier(spec)
	msg := sprintf(
		"%s: tool %q builds from source; use a prebuilt backend or os-scope to {linux/arm64, macos/x64}",
		[file.path, name],
	)
}

# `ubi:` is deprecated; the `http:` backend replaces it.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, _ in file.contents.tools
	startswith(name, "ubi:")
	msg := sprintf("%s: tool %q uses the deprecated ubi backend; use http: instead", [file.path, name])
}

# A new `http:` tool must not point at a forge release URL; use the `github:` backend for those.
# `http:` takes a hardcoded URL, so it resolves no versions and verifies nothing: a version bump means editing
# every per-platform URL by hand, and the download arrives with neither the release metadata nor the artifact
# attestation the `github:` backend checks. Naming the repo instead keeps version resolution and verification.
#
# The entries below predate the rule. Two groups, kept apart because only one is a candidate for removal: the
# edge-toolkit/core ones are this repo's own upstream-cache mirrors, where a pinned URL plus the `checksum` the
# checksums policy enforces is the documented pattern and `github:` cannot express what is being fetched. The
# third-party ones are the ones to migrate to `github:` as they come up for maintenance.
allowed_http_forge_url := {
	# This repo's own upstream-cache mirror releases -- the documented pattern, not migration candidates.
	"http:augeas",
	"http:busybox",
	"http:dart-typegen",
	"http:et-rp",
	"http:gnupg-w32",
	"http:rp-wasm",
	# Third-party forge releases predating the rule; migrate to `github:` when each is next touched.
	"http:oxfmt",
	"http:oxlint",
	"http:pyodide",
	"http:rustfs",
	"http:webr",
}

forge_url(url) if contains(url, "github.com")

forge_url(url) if contains(url, "gitlab.com")

http_forge_msg := "%s: tool %q fetches %s over http:; use the github: backend so versions resolve and artifacts verify"

# An `http:` tool must not fetch from a forge URL; use the github: backend instead.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, tool in file.contents.tools
	startswith(name, "http:")
	not name in allowed_http_forge_url
	forge_url(tool.url)
	msg := sprintf(http_forge_msg, [file.path, name, tool.url])
}

# No per-platform URL of an `http:` tool may point at a forge either.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, tool in file.contents.tools
	startswith(name, "http:")
	not name in allowed_http_forge_url
	some platform in tool.platforms
	forge_url(platform.url)
	msg := sprintf(http_forge_msg, [file.path, name, platform.url])
}

# Tools should work on every OS (AGENTS.md "Tools must work on every OS").
# Any os-scoped [tools] entry must be in this list -- a genuinely platform-specific tool, a per-platform backend pair
# that still covers every OS (findutils, ryl), or an optional tool that self-skips on the omitted platform (pipx:torch).
allowed_os_scoped_tool := {
	# action-validator (aqua) has no Windows build, so it is os-scoped off Windows.
	# config.windows.toml installs cargo:action-validator there instead (cargo-quickinstall msvc prebuilt).
	"action-validator",
	# conda-forge builds no gnupg for Windows, where conda:m2-gnupg stands in.
	"conda:gnupg",
	# The msys2 mirror packages are noarch conda builds that install only on Windows.
	"conda:m2-gnupg",
	"conda:m2-make",
	"http:chromedriver",
	"pipx",
	"pipx:torch",
	"npm:pnpm",
	"pnpm",
	"github:christianhelle/openapi2zig",
	"github:owenlamont/ryl",
	"github:uutils/findutils",
	# agent-lint publishes three targets and no more: macOS arm64 and Linux x86_64/aarch64.
	# There is no Windows or macOS x86_64 asset to install, so agent-lint-check skips on those two.
	"github:zhupanov/agent-lint",
	# macmon is an Apple Silicon monitor with no Linux/Windows build, so the o2-macmon task scopes it to macOS.
	"github:vladkens/macmon",
	# nvidia_gpu_exporter is the Linux NVIDIA GPU path for o2-nvidia; Windows uses windows_exporter, macOS macmon.
	"github:utkuozdemir/nvidia_gpu_exporter",
	# windows_exporter is a Windows-only host/GPU Prometheus exporter, so the o2-winmetrics task scopes it to Windows.
	"github:prometheus-community/windows_exporter",
	"cargo:findutils",
	# cargo-rail is covered by two per-platform entries.
	# The github prebuilt covers every platform upstream ships an archive for; a cargo source build covers macos/x64.
	"github:loadingalias/cargo-rail",
	"cargo:cargo-rail",
	# agnix is covered by two per-platform entries.
	# The github prebuilt covers every platform upstream ships an archive for; a cargo source build covers macos/x64.
	"github:agent-sh/agnix",
	"cargo:agnix-cli",
	# hk is covered by two per-platform entries.
	# The github prebuilt covers every platform upstream ships one for; a cargo source build covers macos/x64.
	"github:jdx/hk",
	"cargo:hk",
	# cargo-deny is covered by two per-platform entries.
	# The aqua prebuilt covers every platform upstream ships one for; a cargo source build covers macos/x64.
	"aqua:EmbarkStudios/cargo-deny",
	"cargo:cargo-deny",
	# vector is the OTLP store-and-forward relay, covered by two per-platform entries.
	# The aqua prebuilt covers every platform upstream ships (no darwin/amd64 asset exists); a cargo source
	# build from the same git tag covers macos/x64. Between the two every platform is covered.
	"aqua:vectordotdev/vector",
	"cargo:vectordotdev/vector",
	# rustfs is the S3 server the storage backend test runs against, covered by two per-platform entries.
	# http: names an upstream asset for every platform that ships one; a cargo source build from the same git
	# tag covers macos/x64, which has no prebuilt at all. Between the two every platform is covered.
	"cargo:rustfs/rustfs",
	"http:rustfs",
	"cargo:ryl",
	# http:et-rp is os-scoped to only those platforms whose tarball is already in the rp-v<N> release.
	# Add a platform by dispatching the upstream-cache.yaml workflow on that host.
	"http:et-rp",
	# cargo:cargo-expand: gnullvm source-build fails, so os-scoped off Windows (msvc override in config.windows.toml).
	"cargo:cargo-expand",
	# cargo:dart-typegen is os-scoped to non-Windows because the gnullvm rust host fails on Windows source-builds.
	# It trips `error[E0463]: can't find crate for 'core'`; coverage is preserved via http:dart-typegen in
	# config.windows.toml, which serves the upstream-cache prebuilt.
	"cargo:dart-typegen",
	# cargo:wasm-opt: gnullvm source-build fails, so os-scoped off Windows (msvc override in config.windows.toml).
	"cargo:wasm-opt",
	# cargo:kani-verifier: Kani has no Windows build; cargo-quickinstall has a prebuilt for each Linux and macOS target.
	"cargo:kani-verifier",
	# github:mstorsjo/llvm-mingw: its clang-tidy analyzes the Windows-only mingw-shim C.
	# config.zig.toml scopes it to linux/macos, the check hosts lacking it; Windows reuses its own via auto_env.
	"github:mstorsjo/llvm-mingw",
	# conda:clang: a wasm-capable LLVM clang for the wasm-coverage builds (minicov's C profiler runtime).
	# config.coverage.toml scopes it to linux/macos, the only hosts the wasm coverage runs on.
	"conda:clang",
	# http:onnxruntime-gpu: ONNX Runtime 1.22's GPU build is published as a NuGet package for Linux x64 alone.
	# config.cuda.toml, loaded only by an opt-in MISE_ENV, scopes it there; every other host keeps the CPU build.
	"http:onnxruntime-gpu",
}

# A tool must not be os-scoped unless allowlisted, since every tool must work on every OS.
# The Windows target envs are the exception, where the scope is required instead.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	not file.path in windows_target_envs
	some name, spec in file.contents.tools
	is_object(spec)
	spec.os
	not allowed_os_scoped_tool[name]
	msg := sprintf("%s: tool %q is os-scoped; tools must work on every OS (or allowlist it)", [file.path, name])
}

# The target envs that build for a Windows target, loaded with MISE_ENV only on a Windows host.
windows_target_envs := {".mise/config.mingw.toml", ".mise/config.msvc.toml"}

# A Windows target env declares a tool, or an entry of a tool array, without `os = ["windows"]`.
# mise resolves a tool for every `lockfile_platforms` entry whichever file declares it, so a Windows-only tool fails
# the install unless the scope says so, and every tool needs it, so one added later is covered before anyone checks:
#   mise ERROR failed to resolve conda:m2-coreutils for linux-arm64: failed to solve m2-coreutils for linux-arm64
# observed with mise 2026.12.0 at https://github.com/edge-toolkit/core/actions/runs/47229391743/job/144692156022.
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

windows_scoped(entry) if entry.os == ["windows"]

# A [vars]/[env] value that hard-codes a tool's install path embeds the tool's version as a path segment.
# Examples are the absolute linker in config.windows.toml, or the libpython rpath in config.toml. mise installs a tool
# to `installs/<dir>/<version>`, <dir> being the tool name with `:`, `/` and (seen on the github backend) `_` turned
# into `-`, as winlibs_mingw lands under github-brechtsanders-winlibs-mingw; both spellings are registered. Those
# versions must track the `[tools]` pin, since a bump that updates the tool but not the var points at a missing dir,
# and the pins come from every file (--combine), since a var in config.<os>.toml can reference one in config.toml.
install_dirs(name) := {base, replace(base, "_", "-")} if {
	base := replace(replace(name, ":", "-"), "/", "-")
}

tool_versions contains [dir, version] if {
	some file in paths.files
	is_mise(file)
	some name, version in file.contents.tools
	is_string(version)
	some dir in install_dirs(name)
}

tool_versions contains [dir, version] if {
	some file in paths.files
	is_mise(file)
	some name, spec in file.contents.tools
	is_object(spec)
	some dir in install_dirs(name)
	version := spec.version
}

# Every [vars]/[env] string, tagged with where it came from for the message.
# An entry is either the string itself or mise's directive table, whose `default` mise loads the same way.
config_strings contains entry if {
	some file in paths.files
	is_mise(file)
	some kind in ["vars", "env"]
	some key, value in object.get(file.contents, kind, {})
	entry := {"path": file.path, "kind": kind, "key": key, "value": entry_string(value)}
}

entry_string(value) := value if is_string(value)

entry_string(value) := value.default if {
	is_object(value)
	is_string(value.default)
}

# An install path embeds a tool's version as the segment right after the tool's install dir.
# Yield every embedded version that isn't a pinned version of that tool. The captured segment is restricted to version
# chars so it stops at the next path separator OR a trailing delimiter (a quote, `;`, ...) when the path is spliced into
# a larger string (as in Dockerfile ENV/RUN lines). The Dockerfile policy shares it as data.mise.version_drift.
version_drift(value) := {drift |
	some [dir, _] in tool_versions
	pattern := $`(?:^|[\\/}]){dir}[\\/]([A-Za-z0-9._-]+)`
	some m in regex.find_all_string_submatch_n(pattern, value, -1)
	seg := m[1]
	not [dir, seg] in tool_versions
	pinned := concat(", ", sort({v | some [d, v] in tool_versions; d == dir}))
	drift := {"dir": dir, "seg": seg, "pinned": pinned}
}

# A mise install path that a config string embeds must name the version [tools] pins.
deny contains msg if {
	some entry in config_strings
	contains(entry.value, "installs")
	some d in version_drift(entry.value)
	msg := sprintf(
		"%s: %s %q embeds %q version %q, but [tools] pins it to %q -- keep them in sync",
		[entry.path, entry.kind, entry.key, d.dir, d.seg, d.pinned],
	)
}

# A [vars] value must double every `$` that is meant for a shell.
# mise expands `$NAME` and `${NAME}` in a [vars] value against the environment it loads the config in, before any
# task runs; a task `run` body gets no such pass. A shell snippet kept in [vars] -- a variable it sets, a `${OS:-}`
# guard -- therefore reaches mise first, which substitutes a name the loading environment happens to set and leaves
# an unset one in place, warning on every load:
#     mise WARN  env var 'tsgolint' is not defined and will be left unexpanded, referenced by `tsgolint_env` in
#     D:\a\core\core\.mise\config.js.toml. Use ${tsgolint:-} to default to an empty string and suppress this warning.
# `$$` is mise's escape for a literal `$`, so write `$$name` for the shell, and `{{ env.NAME }}` to read the loading
# environment on purpose. An odd run of `$` before a name or `{` is the unescaped case; `$(` and `$1` are never
# expanded, so either spelling passes. A warning only fires where the template around the snippet renders it, which
# can be one OS alone, so this reads the TOML unrendered to catch it on every lane. Check-only: conftest has no fix
# pass, and the right rewrite depends on whether the value meant the shell or the loading environment.
unescaped_dollar := `(?:^|[^$])(?:\$\$)*(\$\{?[A-Za-z_][A-Za-z0-9_]*)`

deny contains msg if {
	some entry in config_strings
	entry.kind == "vars"
	tokens := {m[1] | some m in regex.find_all_string_submatch_n(unescaped_dollar, entry.value, -1)}
	count(tokens) > 0
	msg := sprintf(
		"%s: [vars] %q has unescaped %s -- write $$ for the shell, or {{ env.NAME }} for the environment",
		[entry.path, entry.key, concat(", ", sort(tokens))],
	)
}

tool_version_str(spec) := spec if is_string(spec)

tool_version_str(spec) := spec.version if is_object(spec)

# python must be pinned to a full version triple (X.Y.Z), not a minor alias.
# mise installs it under a dir named after the request and only symlinks the X.Y alias, and that symlink isn't created
# on the Windows runner -- so the py3_* interpreter paths (and the version_drift check above) need the exact patch dir.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	version := tool_version_str(file.contents.tools.python)
	not regex.match(`^[0-9]+\.[0-9]+\.[0-9]+$`, version)
	msg := sprintf("%s: python must be pinned to a full version triple, got %q", [file.path, version])
}
