# .mise/config*.toml policy.
# Run over conftest's `--combine` input (an array of {path, contents}) with `--namespace mise`.
package mise

import data.paths

is_mise(file) if startswith(file.path, ".mise/config")

# A task `run` must be a string, not an array.
# taplo's reorder_arrays would re-sort the commands of an array form and scramble the sequence.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_array(task.run)
	msg := sprintf("%s: task %q run must be a string, not an array", [file.path, name])
}

# A multiline `run` must use `shell = "{{ vars.task_shell }}"`.
# This makes a failing command fail the task instead of being masked. The xtrace variant (`task_shell_trace`) is
# also accepted: it prints every command as it runs, used on the Windows OS-specific preinstall where full transcripts
# matter for diagnosing busybox-ash + path-mangling failures. `task_shell_plain` is deliberately absent -- it carries
# no `-e`, which is exactly the masking this rule exists to prevent. Conftest reads the TOML unrendered, so these are
# the literal template strings rather than the shell command lines they expand to.
allowed_run_shells := {"{{ vars.task_shell }}", "{{ vars.task_shell_trace }}"}

deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.run)
	contains(task.run, "\n")

	# Read `shell` through object.get rather than naming it directly.
	# `in` is a builtin, so OPA hoists its operands out of the negation and has to ground them first: a task
	# with no `shell` key at all made that hoist fail, which failed the whole body and let the commonest
	# mistake -- forgetting the key outright -- through while a wrong value was still caught.
	not object.get(task, "shell", "") in allowed_run_shells
	msg := sprintf(
		"%s: task %q has a multiline run; set shell = \"{{ vars.task_shell }}\" (or task_shell_trace for xtrace)",
		[file.path, name],
	)
}

# Task descriptions must be single-line.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.description)
	contains(task.description, "\n")
	msg := sprintf("%s: task %q description must be a single line", [file.path, name])
}

# `compgen` is a bash builtin that busybox-w32 ash (Nano Server's shell) does not provide.
# A task using it fails on Nano with the literal error `<compgen>: not found` (verified in the build-rp-native task).
# The whole run body is checked, comments included. config.maint.toml is exempt: maintainer-only, never runs on Nano.
# POSIX-portable alternatives are `[ -e "$prefix/bin/foo" ] || [ -e "$prefix/bin/foo.exe" ]` for an existence check
# and `for f in "$prefix/bin/foo"*` to walk a literal glob (no match leaves the literal as the loop var).
deny contains msg if {
	some file in paths.files
	is_mise(file)
	file.path != ".mise/config.maint.toml"
	some name, task in file.contents.tasks
	is_string(task.run)
	regex.match(`\bcompgen\b`, task.run)
	msg := sprintf(
		"%s: task %q uses `compgen`, which is bash-only -- busybox ash (Nano) errors `compgen: not found`",
		[file.path, name],
	)
}

# A task `run` must not embed version-like text (an `X.Y.Z` literal), comments included.
# A version baked into a run body silently goes stale when the pin it mirrors is bumped, and version_drift checks
# only [vars]/[env] values. Keep it in a [vars] entry beside the [tools] pin and template it in with
# `{{ vars.<name> }}`. config.maint.toml is exempt: its maintainer-only tasks probe specific upstream versions.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	file.path != ".mise/config.maint.toml"
	some name, task in file.contents.tasks
	is_string(task.run)
	some m in regex.find_all_string_submatch_n(`[0-9]+\.[0-9]+\.[0-9]+`, task.run, -1)
	msg := sprintf(
		"%s: task %q run embeds version-like text %q -- move it into a [vars] entry beside the pin it tracks",
		[file.path, name, m[0]],
	)
}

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

# Linux + macOS preinstall MUST read its prerequisite package list from the Dockerfile.
# The Dockerfile's ARGs are the single source of truth, which a hardcoded check would silently drift from, so the
# preinstall body must name the ARGs it parses. macOS follows the apt naming: COMMON_PACKAGES + APT_PACKAGES. Linux
# checks apt and dnf hosts from [bootstrap.packages], which the dockerfile policy holds to these same ARGs; only its
# Azure Linux / openSUSE arm still parses the file, with the RPM-family list.
required_package_args := {
	".mise/config.linux.toml": {"COMMON_PACKAGES", "DNF_PACKAGES"},
	".mise/config.macos.toml": {"APT_PACKAGES", "COMMON_PACKAGES"},
}

# Each OS's preinstall task must read its package lists from the Dockerfile ARGs.
deny contains msg if {
	some file in paths.files
	some required in required_package_args[file.path]
	task := file.contents.tasks.preinstall
	not contains(task.run, required)
	msg := sprintf(
		"%s: tasks.preinstall.run must reference %s (Dockerfile is the single source of truth)",
		[file.path, required],
	)
}

# Every arg or flag a task declares in its `usage` spec must be read by its `run` body.
#
# mise validates the CALLER's arguments against the spec -- an unknown arg or a missing required one is rejected up
# front -- but nothing checks the other side, so a task can declare an arg, accept it happily, and then ignore it.
# `parfit-fmt` did exactly that for months: it declared `arg "[file]..."` and guarded on a name that was not set, so
# every invocation took the no-arguments branch and reflowed every tracked Rust file instead of the ones it was
# handed. Nothing failed; the blast radius was just silently the whole repo.
#
# The variable mise exports is `usage_` plus the declared name lowercased with `-` turned into `_`, so `--dry-run`
# arrives as `$usage_dry_run`. Matching on the name alone (rather than the whole `${...}` form) keeps this true for
# a body that reads `$usage_out`, `"$usage_out"` or `${usage_out:?...}` alike.
#
# Measured rather than assumed, because mise exports a different spelling on each platform.
# An `env` dump from inside a task body on mise 2026.9.1 macos-arm64 lists the lowercase names and nothing else: an
# arg declared `<report>` arrives as `usage_report`, with no `USAGE_REPORT` present at all. The same dump on mise
# 2026.11.13 windows-x64 lists `USAGE_REPORT` and nothing lowercase, and the shell running a body there resolves a
# name case-sensitively, so neither spelling reaches an argument on both platforms as mise leaves it.
# `.mise/task-shell.sh` copies the Windows names down to the lowercase ones before the body runs, which makes
# lowercase the spelling a body can rely on everywhere, and therefore the only one this rule accepts.
usage_vars(spec) := vars if {
	declarations := array.concat(
		regex.find_all_string_submatch_n(`arg\s+"[<\[]([A-Za-z0-9_-]+)`, spec, -1),
		regex.find_all_string_submatch_n(`flag\s+"--([A-Za-z0-9_-]+)`, spec, -1),
	)
	vars := {var |
		some declaration in declarations
		var := sprintf("usage_%s", [lower(replace(declaration[1], "-", "_"))])
	}
}

# Every usage arg a task declares must be read by its run body.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.usage)
	is_string(task.run)
	some var in usage_vars(task.usage)
	not contains(task.run, var)
	msg := sprintf("%s: task %q declares a usage arg its run never reads as $%s", [file.path, name, var])
}

# The uppercase spelling is a no-op everywhere except Windows, so it is rejected on sight.
#
# Called out separately from the rule above so the message names the actual mistake rather than reporting the arg as
# unused. Unguarded it is an unset variable, which the task shell's `set -u` turns into an immediate failure; behind
# a `${...:-}` guard it is worse, because the task then runs to completion having silently taken the "no argument
# given" branch. Flagged wherever it appears, including in a body whose declared args are read correctly elsewhere,
# so the two spellings never get mixed within one task.
deny contains msg if {
	some file in paths.files
	is_mise(file)
	some name, task in file.contents.tasks
	is_string(task.run)
	regex.match(`\$\{?USAGE_[A-Z]`, task.run)
	msg := sprintf("%s: task %q reads $USAGE_* -- mise exports usage args lowercased, as $usage_*", [file.path, name])
}
