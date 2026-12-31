# The tools the mise policy's [tools] rules make an exception for, one list per rule.
# They share the package with the rules that read them, and sit apart because an entry has to name its tool, which the
# mention bans otherwise reserve for that tool's own config.
package mise

# The `cargo:` tools allowed outside the second-tier platforms.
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

# The `http:` tools allowed to fetch from a forge.
# They predate the rule. Two groups, kept apart because only one is a candidate for removal: the edge-toolkit/core
# ones are this repo's own upstream-cache mirrors, where a pinned URL plus the `checksum` the checksums policy enforces
# is the documented pattern and `github:` cannot express what is being fetched. The third-party ones are the ones to
# migrate to `github:` as they come up for maintenance.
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

# The tools allowed an `os` scope.
# Each is a genuinely platform-specific tool, a per-platform backend pair that still covers every OS (findutils, ryl),
# or an optional tool that self-skips on the omitted platform (pipx:torch).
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
	# regal is covered by two per-platform entries.
	# The aqua prebuilt covers every platform upstream ships one for; a go source build covers macos/x64.
	"aqua:StyraInc/regal",
	"go:github.com/open-policy-agent/regal",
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
