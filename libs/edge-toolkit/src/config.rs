use std::path::{Path, PathBuf};
use std::time::Duration;

use command_error::CommandExt as _;
use fs_err as fs;
use serde::{Deserialize, Serialize};
use serde_default::DefaultFromSerde;
use serde_inline_default::serde_inline_default;
use tracing::{info, warn};

use crate::args::executable_name;
use crate::auth::BasicAuth;
use crate::ports::Services;

/// Localhost address 127.0.0.1 .
pub const LOCALHOST: &str = "127.0.0.1";

/// The directory of each module type, relative to the project root: one per runtime that loads the modules in it.
pub const MODULE_TYPE_DIRS: [&str; 4] = ["modules/core", "modules/pyo3", "modules/wasi", "modules/web"];

/// Whether a config value names the "disabled" state: `none`, `off`, or `disabled`.
///
/// Matched case-insensitively, ignoring surrounding whitespace.
///
/// These sentinels let an `Option<_>` env-var field be set to `None`. A blank value can't serve that role -- `serde-
/// env` drops empty-valued vars, so a blank var is indistinguishable from unset (both fall back to the default).
#[must_use]
pub fn is_disabled_sentinel(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("off")
        || trimmed.eq_ignore_ascii_case("disabled")
}

/// Deserialize `Option<T>`, mapping a disable sentinel ([`is_disabled_sentinel`]) to `None`, else `Some(T)`.
///
/// Generic over the inner type, for fields read from env vars via `serde-env`: the value arrives as a string, so this
/// works for any `T` whose `Deserialize` accepts a string scalar (e.g. `bytesize::ByteSize`, `String`). `Duration` is
/// the exception -- its `Deserialize` takes no `15s` -- so use [`deserialize_optional_duration`] for duration fields.
/// Pair either with `#[serde(default = "...")]` for the unset case.
///
/// # Errors
/// Returns the deserializer's error if the value is neither a sentinel nor a
/// valid `T`.
pub fn deserialize_optional<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    use serde::de::IntoDeserializer as _;

    let raw = <String as Deserialize>::deserialize(deserializer)?;
    if is_disabled_sentinel(&raw) {
        return Ok(None);
    }
    let inner: serde::de::value::StrDeserializer<'_, D::Error> = raw.trim().into_deserializer();
    T::deserialize(inner).map(Some)
}

/// [`deserialize_optional`] for `Option<Duration>` fields, parsing a duration such as `15s`, `500ms` or `1m30s`.
///
/// The format is jiff's "friendly" one, units from hours down to nanoseconds, largest first; an ISO 8601 duration
/// such as `PT15S` is read too. Days and longer units are refused, having no fixed length. Separate from the generic
/// [`deserialize_optional`] because `Duration`'s own `Deserialize` expects a `{secs, nanos}` struct, not a string.
///
/// # Errors
/// Returns the deserializer's error if the value is neither a sentinel nor a
/// valid duration.
pub fn deserialize_optional_duration<'de, D>(deserializer: D) -> Result<Option<Duration>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::IntoDeserializer as _;

    let raw = <String as Deserialize>::deserialize(deserializer)?;
    if is_disabled_sentinel(&raw) {
        return Ok(None);
    }
    let inner: serde::de::value::StrDeserializer<'_, D::Error> = raw.trim().into_deserializer();
    jiff::fmt::serde::unsigned_duration::friendly::compact::required::deserialize(inner).map(Some)
}

/// Helper to find repository root.
///
/// This is the one sanctioned `current_dir()`.
#[expect(
    clippy::disallowed_methods,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    reason = "the one sanctioned current_dir() -- this helper is what the disallowed-methods ban points callers to",
)]
#[must_use]
pub fn get_project_root() -> PathBuf {
    et_path::find_project_root(&std::env::current_dir().unwrap())
}

/// Returns the default module search paths for ws-server.
///
/// Includes the standard workspace paths and any npm packages installed via mise.
#[must_use]
pub fn default_modules_folders() -> Vec<PathBuf> {
    let project_root = get_project_root();
    let mut paths = vec![
        project_root.join("services/ws-server/static"),
        project_root.join("services/ws-wasm-agent"),
        project_root.join("data/model-modules"),
        project_root.join("generated/python-ws"),
        project_root.join("generated/python-rest"),
        project_root.join("libs/python-org"),
        project_root.join("libs/python-edge-toolkit"),
    ];
    paths.extend(MODULE_TYPE_DIRS.map(|dir| project_root.join(dir)));
    // Skip mise-managed module resolution when mise isn't on PATH: the per-package "run `mise install ...`" warnings
    // would just confuse a deployment that has provisioned those modules some other way (or doesn't serve them at all).
    if !mise_is_available() {
        return paths;
    }
    push_module(
        &mut paths,
        &npm_module("onnxruntime-web"),
        mise_npm_modules_path("onnxruntime-web"),
    );
    // stats-gl (the GPU utilisation meter overlay on the ws-server index page). Same npm-package-served-as-a-module
    // pattern as onnxruntime-web above.
    push_module(&mut paths, &npm_module("stats-gl"), mise_npm_modules_path("stats-gl"));
    // Pyodide is installed from its GitHub release tarball (see `.mise/config.python.toml`), not via `npm:pyodide`.
    // mise's http backend extracts the archive flat, so the install dir itself holds `package.json` + every wheel
    // -- the modules service treats the dir as a single module named "pyodide". Fall back to the much smaller
    // `npm:pyodide` install if the full distribution isn't available: browser modules that only need pyodide's runtime
    // (no `micropip.install` of non-stdlib wheels) still work, and contributors who don't need the full set can skip
    // the 200 MB download.
    let pyodide = ModuleSource {
        label: "pyodide".to_owned(),
        route: "pyodide".to_owned(),
        lookup: "`mise where http:pyodide` or `mise where npm:pyodide`".to_owned(),
        install: "mise install".to_owned(),
    };
    let found = mise_where("http:pyodide").or_else(|| mise_npm_modules_path("pyodide"));
    push_module(&mut paths, &pyodide, found);
    // transformers.js (llm1's text-generation runtime). Scoped, so serve its own dir as one module at
    // /modules/@huggingface/transformers, the same way tasks-vision is served below.
    let transformers = "@huggingface/transformers";
    push_module(
        &mut paths,
        &npm_module(transformers),
        mise_npm_package_path(transformers),
    );
    // MediaPipe tasks-vision (pyeye1's FaceLandmarker runtime). A scoped npm package: serve its own dir as a single
    // module at /modules/@mediapipe/tasks-vision (the modules service reads its package.json name).
    let tasks_vision = "@mediapipe/tasks-vision";
    push_module(
        &mut paths,
        &npm_module(tasks_vision),
        mise_npm_package_path(tasks_vision),
    );
    paths
}

/// A mise-installed module served from `/modules/<route>`, and how to find and install it.
pub struct ModuleSource {
    label: String,
    route: String,
    lookup: String,
    install: String,
}

/// The [`ModuleSource`] for an npm package mise installs as `npm:<package>`.
#[must_use]
pub fn npm_module(package: &str) -> ModuleSource {
    ModuleSource {
        label: format!("npm:{package}"),
        route: package.to_owned(),
        lookup: "`mise where`".to_owned(),
        install: format!("mise install npm:{package}"),
    }
}

/// Add `found` to `paths`, or warn that `source` is not installed and its route will 404.
#[expect(
    clippy::cognitive_complexity,
    reason = "the score is info!/warn! expansion; the body branches once",
)]
pub fn push_module(paths: &mut Vec<PathBuf>, source: &ModuleSource, found: Option<PathBuf>) {
    let ModuleSource {
        label,
        route,
        lookup,
        install,
    } = source;
    if let Some(path) = found {
        info!("Resolved {label} modules path: {}", path.display());
        paths.push(path);
    } else {
        let effect = format!("requests to /modules/{route}/* will 404");
        warn!("{label} install path not found via {lookup} -- {effect}. Run `{install}` and verify the install.");
    }
}

/// Returns `true` if the `mise` binary is reachable on `PATH`.
///
/// It runs `mise --version` and checks the exit status is 0.
#[must_use]
pub fn mise_is_available() -> bool {
    std::process::Command::new("mise")
        .arg("--version")
        .output_checked()
        .is_ok()
}

/// Guest languages mise loads via `MISE_ENV`.
///
/// Each variant maps to a `.mise/config.<env>.toml` file (e.g. `Self::Python` -> `config.python.toml`) that
/// adds that language's toolchain on top of the always-loaded base `.mise/config.toml`. Mirrors `ALL_LANGS` in
/// `.mise/config.toml`; keep the two in sync.
///
/// `strum::IntoStaticStr` derives the canonical lowercase name used in `MISE_ENV` and the config filename;
/// `strum::EnumIter` enumerates all variants in declaration order.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, strum::EnumIter, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
#[non_exhaustive]
pub enum Language {
    Dart,
    Dotnet,
    Java,
    Js,
    Kotlin,
    Python,
    R,
    Rust,
    Zig,
}

impl Language {
    /// Canonical lowercase name as used in `MISE_ENV` and the `config.<name>.toml` filename.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Whether `MISE_ENV` loads the named language config.
///
/// `MISE_ENV` is a comma-separated list of guest-language envs (each adds a `config.<env>.toml`). The unset and
/// explicitly-empty cases mean different things:
///
/// - **`MISE_ENV` unset** (no env var at all): typical local-dev state where
///   the developer's `mise install` covered everything; treat every language
///   as available.
/// - **`MISE_ENV=""`** (set, empty): CI/Docker explicitly narrowed the env
///   to "no guest languages". Every language returns false; work that
///   depends on a guest-env tool skips cleanly.
///
/// Used to gate work on live-installed tools: when CI narrows `MISE_ENV` for faster feedback (e.g. `dotnet,rust`),
/// work that depends on a tool in a dropped env (e.g. `http:pyodide` from the `python` env) can skip cleanly instead
/// of panicking.
///
/// When the language is absent (`MISE_ENV=""` or a list that omits it), a skip line naming the language is emitted to
/// stderr, so callers only need to branch on the returned bool -- they don't repeat the message themselves.
#[must_use]
pub fn mise_env_includes(language: Language) -> bool {
    const MISE_ENV: &str = "MISE_ENV";
    let Ok(value) = std::env::var(MISE_ENV) else {
        return true;
    };
    let included = !value.is_empty() && value.split(',').any(|seg| seg.trim() == language.as_str());
    if !included {
        #[expect(
            clippy::print_stderr,
            reason = "intentional skip notice to stderr so callers don't repeat the message themselves",
        )]
        {
            eprintln!("MISE_ENV omits `{}`", language.as_str());
        }
    }
    included
}

/// Returns the install path for a `mise` tool, e.g. `mise where npm:onnxruntime-web`.
#[must_use]
pub fn mise_where(tool: &str) -> Option<PathBuf> {
    // `output_checked` folds the spawn check and the non-zero-exit check together, so a missing tool or a failed `mise
    // where` both short-circuit to `None` without a manual `status.success()` guard.
    let output = std::process::Command::new("mise")
        .args(["where", tool])
        .output_checked()
        .ok()?;
    let stdout = std::str::from_utf8(&output.stdout).ok()?;
    let path = PathBuf::from(stdout.trim());
    path.is_dir().then_some(path)
}

/// Module directories for every npm package the mise config active in the current directory declares.
///
/// This is what lets a deployment say which modules it serves exactly once, in its `[tools]` table, instead of
/// repeating the list as paths it cannot know: mise reports where it put each package, and the layout probing below
/// turns that into the directory holding the `package.json`.
///
/// Scoped to `--current`, so it answers with the tools of the config in scope rather than everything ever installed on
/// the machine -- two deployments on one host each see their own modules. It follows that the process has to run where
/// that config applies, which for a generated deployment is the directory holding its `mise.toml`.
///
/// An empty list is returned rather than an error for every failure: mise absent, a config that declares no npm tools,
/// output that will not parse. A deployment that expected modules gets the same outcome as one that asked for none,
/// which the caller reports as a module that cannot be found.
#[must_use]
pub fn mise_staged_module_dirs() -> Vec<PathBuf> {
    let Some(payload) = mise_current_tools() else {
        return Vec::new();
    };
    staged_module_dirs_from_tool_list(&payload)
}

/// The module directories named by a `mise ls --current --json` payload.
///
/// Split from [`mise_staged_module_dirs`] so the shape of the payload can be exercised without a `mise` to produce it.
/// Every failure is a silent omission -- output that will not parse, a listing that is not an object, a tool of some
/// other backend, an entry with no version or no install path, and an install whose directory holds the package in no
/// layout this knows. A deployment that expected a module gets the same outcome as one that never asked for it, which
/// the caller reports as a module it cannot find.
#[must_use]
pub fn staged_module_dirs_from_tool_list(tool_list_json: &[u8]) -> Vec<PathBuf> {
    let Ok(listed) = serde_json::from_slice::<serde_json::Value>(tool_list_json) else {
        return Vec::new();
    };
    let Some(tools) = listed.as_object() else {
        return Vec::new();
    };
    tools
        .iter()
        .filter_map(|(tool, versions)| {
            let package = tool.strip_prefix("npm:")?;
            let install = versions.get(0)?.get("install_path")?.as_str()?;
            find_npm_modules_path_in(Path::new(install), package).map(|dir| dir.join(package))
        })
        .collect()
}

/// Returns the directory containing `<package>` for an `npm:<package>` mise install.
///
/// I.e. the `node_modules` directory you'd point `MODULES_PATHS` at. Calls `mise where npm:<package>` to find the
/// install root, then delegates to [`find_npm_modules_path_in`] to handle the per-backend layout differences. Returns
/// `None` if `mise where` fails or the package isn't present in any supported layout.
#[must_use]
pub fn mise_npm_modules_path(package: &str) -> Option<PathBuf> {
    let install = mise_where(&format!("npm:{package}"))?;
    find_npm_modules_path_in(&install, package)
}

/// The package's own directory (`<node_modules>/<package>`) rather than its parent `node_modules`.
///
/// Use this to serve a single scoped npm package (e.g. `@mediapipe/tasks-vision`) as one module at `/modules/<package-
/// name>`: pointing the modules service at the whole `node_modules` tree wouldn't find a nested `@scope/pkg` (the scope
/// dir has no `package.json`), so we push the package dir directly.
#[must_use]
pub fn mise_npm_package_path(package: &str) -> Option<PathBuf> {
    mise_npm_modules_path(package).map(|node_modules| node_modules.join(package))
}

/// Pure-filesystem version of [`mise_npm_modules_path`], resolving a package's `node_modules` directory.
///
/// Given an `<install>` root and a `<package>` name, return the `node_modules` directory that contains `<package>`.
/// Supports the mise npm backends:
///
/// 1. Classical npm/mise (Unix): `<install>/lib/node_modules/<package>`
/// 2. `<install>/node_modules/<package>`, covering both npm on Windows (whose global prefix omits the `lib/`
///    segment) and current mise, whose embedded aube writes that entry as a symlink to
///    `node_modules/.mise/<package>@<version>/node_modules/<package>` -- itself a symlink into the shared
///    aube virtual store. The `is_dir` probe below follows both hops, so one check covers the whole chain.
/// 3. Legacy standalone-aube backend: `<install>/global-aube/<hash>/node_modules/.aube/node_modules/<package>`.
///    Superseded by the `node_modules/.mise/` farm in 2, and kept only so trees an older mise already
///    installed keep resolving; nothing produces this layout any more.
///
/// Tried in that order; returns `None` if no layout has the package.
#[must_use]
pub fn find_npm_modules_path_in(install: &Path, package: &str) -> Option<PathBuf> {
    let classical = install.join("lib/node_modules");
    if classical.join(package).is_dir() {
        return Some(classical);
    }

    let windows = install.join("node_modules");
    if windows.join(package).is_dir() {
        return Some(windows);
    }

    let aube_root = install.join("global-aube");
    if let Ok(entries) = fs::read_dir(&aube_root) {
        for entry in entries.flatten() {
            let node_modules = entry.path().join("node_modules/.aube/node_modules");
            if node_modules.join(package).is_dir() {
                return Some(node_modules);
            }
        }
    }

    None
}

/// `site-packages` directories of every `pipx:` python package `mise` has installed for the current config.
///
/// Intended for pre-populating an embedded interpreter's `sys.path` so the `et-ws-pyo3-runner` can `import` mise-
/// managed packages without the operator wiring `PYTHONPATH` by hand. Runs `mise ls --current --json` once and, for
/// each `pipx:<pkg>` tool, locates its venv `site-packages` via [`find_site_packages_in`]. Best-effort: returns an
/// empty vec if `mise` is unavailable, exits non-zero, or emits output we can't parse.
#[must_use]
pub fn mise_python_site_packages() -> Vec<PathBuf> {
    if !mise_is_available() {
        return Vec::new();
    }
    let Some(listed) = mise_current_tools() else {
        return Vec::new();
    };
    site_packages_from_tool_list(&listed)
}

/// What `mise` reports installed for the config in scope, as the raw `mise ls --current --json` payload.
///
/// Shared by the callers that pick different tools out of the same listing, so the subprocess and its failure handling
/// are written once. `output_checked` errors on both a spawn failure and a non-zero exit, so a best-effort caller
/// collapses to one fallible call with no separate `status.success()` filter.
fn mise_current_tools() -> Option<Vec<u8>> {
    let output = std::process::Command::new("mise")
        .args(["ls", "--current", "--json"])
        .output_checked()
        .ok()?;
    Some(output.stdout)
}

/// The `site-packages` directories named by a `mise ls --current --json` payload.
///
/// Split from [`mise_python_site_packages`] so the shape of the payload can be exercised without a `mise` to produce
/// it. Every failure here is a silent empty list -- an embedded interpreter simply starts with a bare `sys.path` and
/// the first `import` of a mise-managed package fails far from the cause -- so the payload shapes that yield nothing
/// are worth pinning: a body that is not JSON at all, a tool that is not a `pipx:` one, and an install whose directory
/// carries no venv.
#[must_use]
pub fn site_packages_from_tool_list(tool_list_json: &[u8]) -> Vec<PathBuf> {
    let Ok(tools) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(tool_list_json) else {
        return Vec::new();
    };
    tools
        .iter()
        .filter(|(name, _)| name.starts_with("pipx:"))
        .filter_map(|(_, installs)| {
            // Each tool maps to an array of installs; take the active one (or the first, if none is flagged) and read
            // its `install_path`.
            let array = installs.as_array()?;
            let entry = array
                .iter()
                .find(|entry| entry.get("active").and_then(serde_json::Value::as_bool) == Some(true))
                .or_else(|| array.first())?;
            let path = entry.get("install_path").and_then(serde_json::Value::as_str)?;
            Some(PathBuf::from(path))
        })
        .filter_map(|install| find_site_packages_in(&install))
        .collect()
}

/// Pure-filesystem helper returning the venv `site-packages` directory for a mise `pipx:` `<install>` root.
///
/// The venv sits one level down, at `<install>/<pkg>`, for a tool pipx lays out itself, and two levels down, at
/// `<install>/.mise-uv/.venv`, for one mise replays from a recorded uv dependency graph. The `<pkg>` directory name
/// varies, so it is scanned rather than assumed. Returns the first match, or `None` if nothing under `<install>` has
/// either shape.
#[must_use]
pub fn find_site_packages_in(install: &Path) -> Option<PathBuf> {
    fs::read_dir(install).ok()?.flatten().find_map(|pkg| {
        let pkg_path = pkg.path();
        let mut found = venv_site_packages(&pkg_path);
        found.extend(venv_site_packages(&pkg_path.join(".venv")));
        found.into_iter().next()
    })
}

/// The `site-packages` directories present in the venv rooted at `venv`, Windows layout first.
///
/// The venv's library dir is `lib/python<X.Y>` on POSIX and `Lib` (no Python version subdir) on Windows; the Python
/// version varies, so it is scanned rather than assumed. A directory that is not a venv yields none.
fn venv_site_packages(venv: &Path) -> Vec<PathBuf> {
    let posix_layouts = fs::read_dir(venv.join("lib"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|py| py.file_name().to_string_lossy().starts_with("python"))
        .map(|py| py.path().join("site-packages"));
    std::iter::once(venv.join("Lib").join("site-packages"))
        .chain(posix_layouts)
        .filter(|site_packages| site_packages.is_dir())
        .collect()
}

/// Default service label name for use in OpenTelemetry.
///
/// Removes "-server" suffix from the invoked executable name if present, such as binary name `et-ws-server`.
#[must_use]
pub fn default_trace_service_label() -> String {
    executable_name().replace("-server", "")
}

/// OTLP message data protocol.
///
/// Binary is more compact and efficient, while JSON is more human-readable and easier to debug.
#[expect(clippy::exhaustive_enums)]
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "env-schema", derive(schemars::JsonSchema))]
pub enum OtlpProtocol {
    /// Binary messages.
    #[default]
    Binary,
    /// JSON messages.
    JSON,
}

/// OpenTelemetry service config.
#[serde_inline_default]
#[derive(Clone, Debug, DefaultFromSerde, Deserialize)]
#[cfg_attr(feature = "env-schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct OtlpConfig {
    /// OpenTelemetry collector URL.
    #[serde_inline_default(format!("http://{LOCALHOST}:{}/api/default/v1", Services::OtlpCollector.port()))]
    pub collector_url: String,
    /// OpenTelemetry protocol.
    #[serde(default)]
    pub protocol: OtlpProtocol,
    /// OpenTelemetry service label.
    ///
    /// Defaults to the running executable's name, without any `-server` in it.
    #[serde(default = "default_trace_service_label")]
    #[cfg_attr(feature = "env-schema", schemars(extend("default" = null)))]
    pub service_label: String,
    /// OpenTelemetry HTTP basic auth.
    pub auth: Option<BasicAuth>,
}
