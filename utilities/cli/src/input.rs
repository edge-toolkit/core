use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::ValueEnum;
use edge_toolkit::config::get_project_root;
use fs_err as fs;
use serde::{Deserialize, Serialize};

use crate::limits::Limits;
use crate::schedule::Schedule;

/// This repository, as its own workspace manifest states it.
///
/// Compared against rather than merely looked for, because the question it answers is identity: whether the tree this
/// process resolved is the one that builds these artifacts, not whether some Rust project is nearby.
const REPOSITORY_URL: &str = et_org::REPOSITORY_URL;

/// The name a cluster takes when its input does not choose one.
pub const DEFAULT_CLUSTER_NAME: &str = "default";

/// The package every board's firmware is built from, its target picking the board.
const FIRMWARE_PACKAGE: &str = "et-int-ws-server-firmware";
/// What every board's build needs told about the network it joins.
const WIFI_SETUP: &str = "Set `WIFI_NETWORK` and `WIFI_PASSWORD` to the Wi-Fi network the board joins.";

/// The deployment format a scenario is rendered into.
///
/// An enum rather than the string it is written as, because the set is closed and every consumer switches on it: as
/// a string, a misspelling reaches the generator, and the three writers of these files each have to re-decide what an
/// unrecognised one means. Deserialization rejects anything outside the set instead, naming the alternatives, at the
/// point the input is read.
#[expect(
    clippy::exhaustive_enums,
    reason = "OutputType enumerates the supported deployment formats; downstream code matches exhaustively",
)]
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OutputType {
    #[default]
    Mise,
    Dekit,
    #[serde(rename = "process-compose", alias = "process_compose")]
    ProcessCompose,
    #[serde(rename = "docker-compose", alias = "docker_compose")]
    DockerCompose,
    K3s,
    /// The hub alone, as firmware for a Raspberry Pi Pico 2 W.
    #[serde(rename = "firmware-pico2", alias = "firmware_pico2")]
    FirmwarePico2,
    /// The hub alone, as firmware for an ESP32-C6.
    #[serde(rename = "firmware-esp32c6", alias = "firmware_esp32c6")]
    FirmwareEsp32c6,
    /// The hub and the scenario's wasi runners, as firmware for a Pimoroni Pico Plus 2 W.
    #[serde(rename = "firmware-pico-plus2", alias = "firmware_pico_plus2")]
    FirmwarePicoPlus2,
}

/// A board a `firmware-*` format builds the hub for, each the board of exactly one format.
///
/// Only boards with a network of their own are supported, so a board's name leaves out the suffix its vendor gives the
/// networked variant: `pico2` is the Pico 2 W.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Board {
    /// The Raspberry Pi Pico 2 W, over its own Wi-Fi.
    Pico2,
    /// Any ESP32-C6 board, over the chip's own Wi-Fi.
    Esp32c6,
    /// The Pimoroni Pico Plus 2 W, over its own Wi-Fi, with the PSRAM a guest's memory needs.
    PicoPlus2,
}

/// What building, loading and describing one board's firmware takes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoardSpec {
    /// The format that builds firmware for the board.
    pub output_type: OutputType,
    /// What a person calls the board.
    pub title: &'static str,
    /// The repository task that builds the firmware, reading the modules from `MODULES_*`.
    pub build_task: &'static str,
    /// The firmware's package, whose build for the host serves the same modules from there instead of the board.
    pub package: &'static str,
    /// The firmware image that task leaves, relative to the repository root.
    pub image: &'static str,
    /// The command that loads `image` onto the board, followed by its path.
    pub load_command: &'static str,
    /// How the board is made ready for `load_command`.
    pub load_preparation: &'static str,
    /// What the build needs told about the network the board joins, as a sentence.
    pub network_setup: &'static str,
    /// How big the board's flash is, which bounds what can be built in.
    pub flash: &'static str,
    /// The runner kinds the board's firmware runs beside the hub, none for a board without the memory a guest needs.
    ///
    /// What a guest may import and how much memory it may take, the firmware's build decides, reading the guest it
    /// builds in: the deployment is generated before the module is necessarily built, so this is only the kind.
    pub runners: &'static [&'static str],
}

impl Board {
    /// Every board, each with a `firmware-*` format of its own.
    pub(crate) const ALL: &'static [Self] = &[Self::Pico2, Self::Esp32c6, Self::PicoPlus2];

    /// What building, loading and describing this board's firmware takes.
    #[must_use]
    pub(crate) const fn spec(self) -> BoardSpec {
        match self {
            Self::Pico2 => BoardSpec {
                output_type: OutputType::FirmwarePico2,
                title: "Raspberry Pi Pico 2 W",
                build_task: "build-firmware-pico2w",
                package: FIRMWARE_PACKAGE,
                image: "target/thumbv8m.main-none-eabihf/release/et-ws-server-firmware",
                load_command: "picotool load -x -t elf",
                load_preparation: "hold the board's BOOTSEL button while plugging it in",
                network_setup: WIFI_SETUP,
                flash: "4 MiB",
                runners: &[],
            },
            Self::Esp32c6 => BoardSpec {
                output_type: OutputType::FirmwareEsp32c6,
                title: "ESP32-C6",
                build_task: "build-firmware-esp32c6",
                package: FIRMWARE_PACKAGE,
                image: "target/riscv32imac-unknown-none-elf/release/et-ws-server-firmware",
                load_command: "espflash flash --monitor --log-format defmt",
                load_preparation: "plug the board in over USB, where espflash finds it",
                network_setup: WIFI_SETUP,
                flash: "4 MiB",
                runners: &[],
            },
            Self::PicoPlus2 => BoardSpec {
                output_type: OutputType::FirmwarePicoPlus2,
                title: "Pimoroni Pico Plus 2 W",
                build_task: "build-firmware-pico-plus2w",
                package: FIRMWARE_PACKAGE,
                image: "target/thumbv8m.main-none-eabihf/release/et-ws-server-firmware",
                load_command: "picotool load -x -t elf",
                load_preparation: "hold the board's BOOTSEL button while plugging it in",
                network_setup: WIFI_SETUP,
                flash: "16 MiB",
                runners: &["wasi"],
            },
        }
    }
}

/// The hardware one machine of a scenario is, which decides what it can run and how its share reaches it.
///
/// A board's firmware holds what its build put in it, so a machine naming one takes only the parts that firmware has:
/// the hub, and the runner kinds that board's firmware hosts. `Unspecified` names no hardware, and is any machine
/// with mise and this repository's toolchain on it, running its share as the format's own tasks.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
pub enum Device {
    /// No hardware named: a machine that runs its share as the format's tasks, as every machine did before devices.
    #[default]
    Unspecified,
    /// The Raspberry Pi Pico 2 W, running the hub as firmware.
    Pico2,
    /// An ESP32-C6 board, running the hub as firmware.
    Esp32c6,
    /// The Pimoroni Pico Plus 2 W, running the hub and the wasi runners beside it as firmware.
    #[serde(alias = "pico_plus2")]
    PicoPlus2,
}

/// How a machine's share of the scenario is delivered to it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Delivery {
    /// As the tasks of the deployment format, which the machine runs itself.
    Tasks,
    /// As firmware built for the board, loaded onto it.
    Firmware(Board),
}

impl Device {
    /// Whether no hardware is named, which is what a scenario leaving `device:` out means.
    #[must_use]
    pub const fn is_unspecified(&self) -> bool {
        matches!(self, Self::Unspecified)
    }

    /// How a machine of this device gets its share.
    #[must_use]
    pub(crate) const fn delivery(self) -> Delivery {
        match self {
            Self::Unspecified => Delivery::Tasks,
            Self::Pico2 => Delivery::Firmware(Board::Pico2),
            Self::Esp32c6 => Delivery::Firmware(Board::Esp32c6),
            Self::PicoPlus2 => Delivery::Firmware(Board::PicoPlus2),
        }
    }
}

impl OutputType {
    /// Every format, in the order a generated README lists their files and run sections.
    ///
    /// The order is what running each takes and what it offers. The three that need no container runtime come first:
    /// mise, a plain CLI; dekit, a TUI; then process-compose, a TUI that can also schedule. Compose follows because
    /// it needs Docker, and k3s because it needs a Kubernetes cluster such as Rancher Desktop's. The firmware is last,
    /// because it needs a board, and because it deploys the hub and at most the runners the board can hold.
    pub const ALL: &'static [Self] = &[
        Self::Mise,
        Self::Dekit,
        Self::ProcessCompose,
        Self::DockerCompose,
        Self::K3s,
        Self::FirmwarePico2,
        Self::FirmwareEsp32c6,
        Self::FirmwarePicoPlus2,
    ];

    /// The file this format is written to, beside the others in the deployment directory.
    #[must_use]
    pub const fn output_file_name(self) -> &'static str {
        match self {
            Self::Mise => "mise.toml",
            Self::DockerCompose => "compose.yaml",
            Self::K3s => "k3s.yaml",
            Self::Dekit => "dekit.yaml",
            Self::ProcessCompose => "process-compose.yaml",
            Self::FirmwarePico2 => "mise.firmware-pico2.toml",
            Self::FirmwareEsp32c6 => "mise.firmware-esp32c6.toml",
            Self::FirmwarePicoPlus2 => "mise.firmware-pico-plus2.toml",
        }
    }

    /// The format as a scenario's `deployment_type:` and `--output-type` spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mise => "mise",
            Self::DockerCompose => "docker-compose",
            Self::K3s => "k3s",
            Self::Dekit => "dekit",
            Self::ProcessCompose => "process-compose",
            Self::FirmwarePico2 => "firmware-pico2",
            Self::FirmwareEsp32c6 => "firmware-esp32c6",
            Self::FirmwarePicoPlus2 => "firmware-pico-plus2",
        }
    }

    /// Whether this format can start an agent on its `schedule:`.
    ///
    /// mise and dekit have no scheduler of their own, so a scheduled agent is refused rather than run continuously, and
    /// a board starts what it runs once, at boot.
    #[must_use]
    pub const fn runs_schedules(self) -> bool {
        !matches!(
            self,
            Self::Mise | Self::Dekit | Self::FirmwarePico2 | Self::FirmwareEsp32c6 | Self::FirmwarePicoPlus2,
        )
    }

    /// Whether this format runs the tasks of a `mise.toml`, so needs what that file names installed first.
    #[must_use]
    pub const fn runs_mise_tasks(self) -> bool {
        matches!(self, Self::Mise | Self::Dekit | Self::ProcessCompose)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ClusterInput {
    pub cluster_name: String,
    /// The format this scenario is rendered into unless `--output-type` overrides it, from `deployment_type:`.
    #[serde(default)]
    pub deployment_type: OutputType,
    /// Where the artifacts a generated deployment consumes come from, from `artifact_source:`.
    ///
    /// Stated, it is honoured as written, in both directions. Left out, it is settled while the input is read -- see
    /// [`infer_artifact_source`] -- so that by the time anything holds a `ClusterInput` the question is answered and
    /// there is no second, later notion of "unset" for a consumer to re-resolve.
    #[serde(default = "infer_artifact_source")]
    pub artifact_source: ArtifactSource,
    /// The agents this cluster runs, from `agents:`.
    ///
    /// Defaults to none, which is a cluster of the hub and its collector and nothing else. That is a real deployment
    /// rather than a degenerate one -- it serves the UI and accepts agents that connect to it -- and it is what a
    /// scenario stating nothing but its name describes.
    #[serde(default)]
    pub agents: Vec<Agent>,
    /// Module directories the scenario names itself, from `module_paths:`, alongside the ones the registry knows.
    ///
    /// Each entry is either a module directory itself or a parent of several, the same two shapes the hub's own
    /// `MODULES_PATHS` accepts. Written relative to the input file, so a scenario can name the modules it keeps beside
    /// it wherever the CLI is run from; reading the input resolves them to absolute paths, so nothing downstream has to
    /// know where the input was.
    ///
    /// These modules come from their directories whatever the artifact source: they belong to whoever wrote the
    /// scenario, so there is no release of them for a published deployment to stage instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_paths: Vec<PathBuf>,
    /// The machines the cluster spans, from `machines:`.
    ///
    /// Empty is a single-host cluster, which is every deployment's shape when the field is left out: everything runs
    /// on the one machine the deployment is started on and reaches the hub at `localhost`. Listed, the first machine
    /// is the server -- it runs the hub and the collector, whose storage is local to it -- and every agent runs on
    /// the machine that lists it, or on the server when none does. Each format splits along the same line: a k3s node
    /// label, a compose profile, a `machine-<name>` mise task and a dekit tag per machine, with a runner off the server
    /// reaching the hub at the server's `address`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<Machine>,
    /// Settings for the processes every deployment runs whatever its agents, from `services:`.
    #[serde(default, skip_serializing_if = "Services::is_unset")]
    pub services: Services,
    /// Optional Kubernetes recovery supervision, from `recovery:`; absent leaves deployment behavior unchanged.
    #[serde(default, skip_serializing_if = "crate::recovery::Recovery::is_unset")]
    pub recovery: crate::recovery::Recovery,
}

/// The processes every deployment runs alongside the agents' runners, each with its own settings.
///
/// A table of its own, and each process a table within it, so a setting a later version adds has a place to go without
/// a new top-level key per process and per setting.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Services {
    /// The NATS server several hubs share, from `services.backplane:`; run only when there is more than one hub.
    #[serde(default, skip_serializing_if = "Service::is_unset")]
    pub backplane: Service,
    /// The telemetry collector, from `services.collector:`.
    #[serde(default, skip_serializing_if = "Service::is_unset")]
    pub collector: Service,
    /// The hub, from `services.hub:`.
    #[serde(default, skip_serializing_if = "HubService::is_unset")]
    pub hub: HubService,
    /// The S3 object store several hubs share, from `services.storage:`; run only when there is more than one hub.
    #[serde(default, skip_serializing_if = "Service::is_unset")]
    pub storage: Service,
}

impl Services {
    /// Whether neither service sets anything, which is how a scenario that predates `services:` reads.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

/// One of the deployment's own processes and the settings the scenario gives it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Service {
    /// Resource limits for the process, from `limits:`; the same fields an agent's `limits:` takes.
    #[serde(default, skip_serializing_if = "Limits::is_unset")]
    pub limits: Limits,
}

impl Service {
    /// Whether the scenario sets nothing for this service.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

/// The hub's settings: the limits every service takes, and the machines it runs on.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct HubService {
    /// Resource limits for each hub process, from `limits:`; the same fields an agent's `limits:` takes.
    #[serde(default, skip_serializing_if = "Limits::is_unset")]
    pub limits: Limits,
    /// The machines that each run a hub of their own, from `machines:`; empty runs one hub, on the server.
    ///
    /// Listed, the server has to be among them, since it also runs the collector and what the hubs share.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<String>,
    /// The hub's ports to publish outside the cluster, by name: `ws` (8080) and `wss` (8443), from `expose:`.
    ///
    /// What lets a browser open a k3s deployment's hub, which is otherwise reachable only from inside the cluster.
    /// Every other format runs the hub on its host's network, where both ports are already open, so there this only
    /// reserves them against an agent exposing the same port on that machine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expose: Vec<String>,
}

/// One port a process listens on that the deployment publishes outside the cluster.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ExposedPort {
    /// The port's name: a Kubernetes port name, so at most 15 lowercase alphanumerics and `-`.
    ///
    /// `http`, `https`, `ws` and `wss` also name the scheme the generated README's link to it takes.
    pub name: String,
    /// The number the process listens on, which is also the one published.
    pub port: u16,
    /// The transport, from `protocol:`; TCP unless stated.
    #[serde(default, skip_serializing_if = "Protocol::is_tcp")]
    pub protocol: Protocol,
}

/// The transport an [`ExposedPort`] carries.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[non_exhaustive]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Tcp,
    Udp,
}

impl Protocol {
    /// Whether this is TCP, the default a scenario need not state.
    #[must_use]
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if passes the field by reference",
    )]
    pub const fn is_tcp(&self) -> bool {
        matches!(self, Self::Tcp)
    }

    /// The name Kubernetes spells the transport with.
    #[must_use]
    pub const fn k8s_name(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }

    /// The name the scenario input spells the transport with.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

impl HubService {
    /// Whether the scenario sets nothing for the hub.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

/// One machine of a multi-machine cluster, and the agents that run on it.
///
/// The agents are listed here rather than each agent naming its machine, so that an agent that names none has no third
/// state to resolve: it runs on the server, which is what an unlisted agent means.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Machine {
    /// What the generated deployment calls the machine: its k3s node label, compose profile, mise task and dekit tag.
    pub name: String,
    /// The host name or IPv4 address the other machines reach this one at.
    pub address: String,
    /// The hardware the machine is, from `device:`; unstated, a machine running its share as the format's tasks.
    #[serde(default, skip_serializing_if = "Device::is_unspecified")]
    pub device: Device,
    /// Names of the agents that run on this machine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<String>,
}

impl Default for ClusterInput {
    /// The smallest cluster that is still valid: named, no agents, rendered the way an unstated input is.
    ///
    /// Not derived, because a derived `cluster_name` is the empty string and an empty name is one of the things
    /// scenario validation exists to reject -- a `Default` that cannot be generated from would be a trap rather than
    /// a starting point. `artifact_source` is the enum's own default rather than the inferred one, because this is the
    /// value with nothing to infer from; reading an input is where a tree gets a say.
    fn default() -> Self {
        Self {
            cluster_name: DEFAULT_CLUSTER_NAME.to_string(),
            deployment_type: OutputType::default(),
            artifact_source: ArtifactSource::default(),
            agents: Vec::new(),
            module_paths: Vec::new(),
            machines: Vec::new(),
            services: Services::default(),
            recovery: crate::recovery::Recovery::default(),
        }
    }
}

/// Which copy of this project's own artifacts a generated deployment addresses.
///
/// `Local` builds everything from the working tree: a Kubernetes manifest names image tags the deploying machine
/// has to produce and import into the node, and a `mise` deployment runs its binaries out of the cargo workspace.
/// `Published` addresses what has been released instead -- container images from the project's registry, binaries from
/// the crates.io releases -- so a deployment consumes the project rather than rebuilding it. What a scenario cannot
/// get either way is an image of its own module set, which no release can hold because the set is particular to that
/// deployment: it is built for the deployment, from the tree's modules or from their releases.
///
/// `Published` is the default because it is the only one of the two that always works. Building from the working tree
/// needs a working tree, so `Local` is an answer available to almost nobody: everyone generating a deployment for their
/// own cluster has the releases and not this repository.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[non_exhaustive]
#[serde(rename_all = "lowercase")]
pub enum ArtifactSource {
    Local,
    #[default]
    Published,
}

/// Settle where an input that did not say gets its artifacts from.
///
/// `Published`, except where there is proof it need not be: inside this repository every artifact can be built from the
/// tree, and building what you are working on is the whole point of generating a deployment there. Anywhere else the
/// releases are the only thing that exists.
#[must_use]
pub fn infer_artifact_source() -> ArtifactSource {
    if running_in_this_repository() {
        ArtifactSource::Local
    } else {
        ArtifactSource::default()
    }
}

/// Whether this process is running inside the repository that builds these artifacts.
///
/// Two decisions turn on it, and they are the same question asked twice: whether a deployment can be built from the
/// tree, and whether a generated credential belongs to a committed fixture or to someone's real deployment. A root with
/// no readable manifest is not this repository, which is the same answer as a root whose manifest belongs to something
/// else, so the read failing needs no handling of its own.
#[must_use]
pub fn running_in_this_repository() -> bool {
    let manifest = get_project_root().join("Cargo.toml");
    fs::read_to_string(&manifest).is_ok_and(|text| manifest_declares_this_repository(&text))
}

/// Whether a workspace manifest is this repository's.
///
/// Split from the file read so the decision is a pure function of the text and can be exercised over every shape a
/// manifest takes -- another project's, one with no `[workspace.package]`, one that is not TOML at all -- none of which
/// is reachable through the caller, since the caller can only ever see whichever manifest the running process happens
/// to sit under. Public for that reason and no other.
#[must_use]
pub fn manifest_declares_this_repository(manifest: &str) -> bool {
    let Ok(parsed) = manifest.parse::<toml::Table>() else {
        return false;
    };
    parsed
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("repository"))
        .and_then(toml::Value::as_str)
        == Some(REPOSITORY_URL)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Agent {
    pub name: String,
    /// Runner that executes this agent's modules, from `runner:`.
    ///
    /// Unset means the modules are only served, for a browser to load and run itself -- which is what every deployment
    /// did before this field existed. Set, the generated deployment also starts a runner process per resource, so the
    /// cluster runs headless.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// Extra environment for this agent's runner processes, from `env:`.
    ///
    /// Every deployment format has somewhere to put these -- a `mise` task's `[env]`, a compose service's
    /// `environment:`, a Kubernetes container's `env:` -- so a scenario that needs a runner configured says so once,
    /// here, rather than the operator editing three generated files that a regeneration overwrites.
    ///
    /// A `BTreeMap` so the rendering is ordered: the outputs are committed and diffed, and a hash map would reorder
    /// them between runs for no reason anyone could act on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The ports this agent's runner listens on and publishes outside the cluster, from `expose:`.
    ///
    /// The module has to bind every address (`0.0.0.0`) to be reachable, and learns its port from `env:`, which is
    /// where the scenario says it. Only a k3s deployment needs this to publish anything: every other format runs the
    /// runner on its host's network, where a port it opens is already open, so there it reserves the port against
    /// anything else exposing it on that machine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expose: Vec<ExposedPort>,
    /// Resource limits each of this agent's runner processes runs under, from `limits:`.
    #[serde(default, skip_serializing_if = "Limits::is_unset")]
    pub limits: Limits,
    /// When this agent's runners are started, from `schedule:`; unset runs them continuously.
    #[serde(default, skip_serializing_if = "Schedule::is_unset")]
    pub schedule: Schedule,
    pub resources: Vec<Resource>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Resource {
    #[serde(rename = "type")]
    pub resource_type: String,
}
