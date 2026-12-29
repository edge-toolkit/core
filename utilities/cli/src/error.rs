use std::path::{Path, PathBuf};

use thiserror::Error;

/// Errors returned by `et-cli` operations.
///
/// Variants carry the path or value they failed on so users can see *what* went wrong, not just the underlying error
/// text. `Io` is `#[from]`-forwarded -- the inner `std::io::Error` arrives from `fs_err`, which already embeds the
/// failing path in its `Display`, so we don't need a path field here.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum CliError {
    /// Recovery settings cannot safely supervise the declared scenario.
    #[error("Invalid recovery scenario: {0}")]
    Recovery(String),
    /// The supervisor's configuration validation rejected the generated policy or bindings.
    #[error(transparent)]
    RecoveryConfig(#[from] et_recovery_supervisor::RecoveryError),
    /// Recovery runtime settings could not be encoded.
    #[error("Recovery configuration encoding failed: {0}")]
    RecoveryEncoding(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),

    // The underlying message carries the whole of what is actionable -- which field, which line, and for a rejected
    // enum the values that would have been accepted -- and a `source` nobody prints is a message that stops at "it did
    // not parse".
    #[error("Failed to parse cluster input YAML: {0}")]
    ParseClusterYaml(#[from] serde_yaml::Error),

    #[error("Failed to parse {path}")]
    ParseToml {
        path: PathBuf,
        // Boxed because `toml::de::Error` is large enough on Windows (with MSVC alignment) to push the enum past
        // clippy's `result_large_err` 128-byte threshold.
        #[source]
        source: Box<toml::de::Error>,
    },

    #[error("Failed to parse {path}")]
    ParseJson {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("Failed to serialize package JSON")]
    SerializeJson(#[source] serde_json::Error),

    #[error("Failed to serialize mise TOML")]
    SerializeToml(#[from] toml::ser::Error),

    #[error("Failed to serialize compose YAML")]
    SerializeYaml(#[from] serde_saphyr::SerializeError),

    // The alternate form is minijinja's long one, which quotes the template lines around the one that failed.
    #[error("Failed to render a deployment template: {0:#}")]
    Template(#[from] minijinja::Error),

    #[error("The hub refused or failed the request: {0}")]
    HubRequest(#[from] reqwest::Error),

    #[error("Expected pyproject.toml or Cargo.toml in module directory {0:?}")]
    MissingManifest(PathBuf),

    #[error("Output path {0:?} has no parent directory")]
    NoParentDir(PathBuf),

    #[error("{0} has no [package] section")]
    MissingPackageSection(PathBuf),

    #[error("{0} contains a non-object dependencies field")]
    NonObjectDependencies(PathBuf),

    #[error("main = {main:?} does not exist in {dir}")]
    MissingMainFile {
        main: String,
        dir: PathBuf,
    },

    #[error(
        "No main file in {dir}; expected {underscored}.{ext} or {hyphenated}.{ext} (override with [ws-module] main)",
    )]
    UnresolvedMainFile {
        dir: PathBuf,
        underscored: String,
        hyphenated: String,
        ext: &'static str,
    },

    #[error("{0} must contain a JSON object")]
    NonObjectPackageJson(PathBuf),

    #[error("Verification root {root:?} maps multiple scenario inputs to the same output directory {output:?}")]
    DuplicateScenarioOutput {
        root: PathBuf,
        output: PathBuf,
    },

    #[error("Verification input file {0:?} has no file stem")]
    MissingFileStem(PathBuf),

    #[error("Verification root {0:?} does not contain any scenario files under */input/*.yaml")]
    NoScenarios(PathBuf),

    #[error("No local module or runtime package found for dependency {0:?}")]
    UnknownDependency(String),

    #[error("npm package {0:?} is not staged by mise; run `mise install npm:{0}`")]
    UnresolvedNpmModule(String),

    #[error("cluster_name {name:?} is not an RFC 1123 label: {reason}")]
    InvalidClusterName {
        name: String,
        reason: String,
    },

    #[error("Agent {agent:?} asks for runner {runner:?}. Supported values are currently: {supported}")]
    UnsupportedRunner {
        agent: String,
        runner: String,
        supported: String,
    },

    #[error("Agent {agent:?} would create runner {name:?}, which is not an RFC 1123 label: {reason}")]
    InvalidRunnerName {
        agent: String,
        name: String,
        reason: String,
    },

    #[error("Agent {agent:?} would create runner {name:?}, a name the generated deployment already uses")]
    ReservedRunnerName {
        agent: String,
        name: String,
    },

    #[error("Runner {name:?} is declared more than once; each runner needs its own name")]
    DuplicateRunnerName {
        name: String,
    },

    #[error("Agent {agent:?} sets {variable}, which the generated deployment derives and must own")]
    ReservedRunnerEnv {
        agent: String,
        variable: String,
    },

    #[error("Machine {name:?} is not an RFC 1123 label: {reason}")]
    InvalidMachineName {
        name: String,
        reason: String,
    },

    #[error("Machine {machine:?} has address {address:?}, which is not a host name or IPv4 address: {reason}")]
    InvalidMachineAddress {
        machine: String,
        address: String,
        reason: String,
    },

    #[error("Machine {name:?} is declared more than once; each machine needs its own name")]
    DuplicateMachineName {
        name: String,
    },

    #[error("Machine {machine:?} lists agent {agent:?}, which the scenario does not declare")]
    UnknownMachineAgent {
        machine: String,
        agent: String,
    },

    #[error("Limits for {process:?} are invalid: {reason}")]
    InvalidLimits {
        process: String,
        reason: crate::limits::LimitsError,
    },

    #[error("Agent {agent:?} sets limits but names no runner, so no deployment starts a process for them to govern")]
    LimitsWithoutRunner {
        agent: String,
    },

    #[error("Agent {agent:?} has schedule {value:?}, which is not a standard cron expression: {reason}")]
    InvalidSchedule {
        agent: String,
        value: String,
        reason: String,
    },

    #[error("Agent {agent:?} has schedule time zone {time_zone:?}, which is not an IANA time zone name")]
    InvalidScheduleTimeZone {
        agent: String,
        time_zone: String,
    },

    #[error("Agent {agent:?} has schedule time zone {time_zone:?}, which the schedulers only know as {canonical:?}")]
    NonCanonicalScheduleTimeZone {
        agent: String,
        time_zone: String,
        canonical: String,
    },

    #[error("Agent {agent:?} sets a schedule but names no runner, so no deployment has a process to start on it")]
    ScheduleWithoutRunner {
        agent: String,
    },

    #[error(
        "Agent {agent:?} sets a schedule, which {output_type} cannot run; use k3s, docker-compose or process-compose",
    )]
    ScheduleUnsupported {
        agent: String,
        output_type: String,
    },

    #[error("The {board} firmware cannot deploy a scenario that {reason}")]
    BoardCannotRun {
        board: &'static str,
        reason: &'static str,
    },

    #[error("Agent {agent:?} names the {runner:?} runner, but the {board} firmware runs only {supported}")]
    BoardRunnerUnsupported {
        board: &'static str,
        agent: String,
        runner: String,
        supported: String,
    },

    #[error("Machine {machine:?} names a device, which {output_type} cannot deliver; only mise-task formats can")]
    DeviceFormatUnsupported {
        machine: String,
        output_type: String,
    },

    #[error(
        "Machine {machine:?} is a {board} with no runner placed on it, and off the hub's machine it runs only those",
    )]
    BoardWithoutRunners {
        machine: String,
        board: &'static str,
    },

    #[error("Module path {0:?} has a name a shell would interpret or a filesystem would not hold; rename it")]
    UnsafeModulePath(PathBuf),

    #[error("Agent {agent:?} is listed on both machine {first:?} and machine {second:?}; an agent runs on one")]
    AgentOnTwoMachines {
        agent: String,
        first: String,
        second: String,
    },

    #[error("services.hub.machines lists {machine:?}, but the scenario has no machines: list them under `machines:`")]
    HubMachinesWithoutMachines {
        machine: String,
    },

    #[error("services.hub.machines lists {machine:?}, which is not one of the scenario's machines")]
    UnknownHubMachine {
        machine: String,
    },

    #[error("services.hub.expose lists {name:?}; the hub's ports are {known}")]
    UnknownHubPort {
        name: String,
        known: String,
    },

    #[error("{owner} exposes a port named {name:?} more than once")]
    DuplicateExposedPortName {
        owner: String,
        name: String,
    },

    #[error("Agent {agent:?} exposes a port named {name:?}, which is not a Kubernetes port name: {reason}")]
    InvalidExposedPortName {
        agent: String,
        name: String,
        reason: String,
    },

    #[error("Agent {agent:?} exposes port {name:?} as 0, which no process can listen on")]
    ZeroExposedPort {
        agent: String,
        name: String,
    },

    #[error("Agent {agent:?} exposes ports but {reason}")]
    ExposeUnsupported {
        agent: String,
        reason: String,
    },

    #[error(
        "{second} exposes {port}/{protocol} on {machine}, where {first} already uses it; one machine has one of each",
    )]
    ExposedPortCollision {
        port: u16,
        protocol: String,
        machine: String,
        first: String,
        second: String,
    },

    #[error("services.hub.machines lists {machine:?} more than once; a machine runs one hub")]
    DuplicateHubMachine {
        machine: String,
    },

    #[error("Machine {machine:?} would run hub {hub:?}, which is not an RFC 1123 label: {reason}")]
    InvalidHubName {
        machine: String,
        hub: String,
        reason: String,
    },

    #[error("services.hub.machines leaves out the server {server:?}, which runs the collector and what the hubs share")]
    HubMachinesWithoutServer {
        server: String,
    },

    #[error("services.{service} is set, but only several hubs run it: list them in services.hub.machines")]
    SharedServiceWithoutHubs {
        service: String,
    },
}

/// Parse `src` as TOML into `T`, attaching `path` to the error on failure.
///
/// Replaces a `.map_err(...)` at every call site.
pub fn parse_toml<T, P>(path: P, src: &str) -> Result<T, CliError>
where
    T: for<'de> serde::Deserialize<'de>,
    P: AsRef<Path>,
{
    match toml::from_str(src) {
        Ok(value) => Ok(value),
        Err(source) => Err(CliError::ParseToml {
            path: path.as_ref().to_path_buf(),
            source: Box::new(source),
        }),
    }
}

/// Parse `src` as JSON into `T`, attaching `path` to the error on failure.
pub fn parse_json<T, P>(path: P, src: &str) -> Result<T, CliError>
where
    T: for<'de> serde::Deserialize<'de>,
    P: AsRef<Path>,
{
    match serde_json::from_str(src) {
        Ok(value) => Ok(value),
        Err(source) => Err(CliError::ParseJson {
            path: path.as_ref().to_path_buf(),
            source,
        }),
    }
}

/// Serialize `value` as pretty JSON, surfacing the failure as [`CliError::SerializeJson`].
///
/// There's no input path to attach.
pub fn serialize_json_pretty<T>(value: &T) -> Result<String, CliError>
where
    T: serde::Serialize,
{
    match serde_json::to_string_pretty(value) {
        Ok(out) => Ok(out),
        Err(source) => Err(CliError::SerializeJson(source)),
    }
}
