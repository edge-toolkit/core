//! What a row says of the machine a measurement ran on, beyond what the probes read from the device itself.
//!
//! That is the operating system's release, the CPU's model, the machine -- or, on a GitHub Actions runner, the runner
//! image and its build, since a runner label such as `macos-latest` names a pool of machines that changes under it --
//! the day, every driver setting in force, and where the run that measured it is on record.
#![expect(
    clippy::single_call_fn,
    reason = "each source of a machine's fields is a named function, read in one place",
)]

use std::collections::BTreeMap;
use std::net::IpAddr;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(any(target_os = "macos", windows))]
use std::process::Command;
use std::sync::OnceLock;

#[cfg(any(target_os = "macos", windows))]
use command_error::CommandExt as _;
use sysinfo::{CpuRefreshKind, Networks, RefreshKind, System};

use crate::config::{self, Config};
use crate::registry::row;

/// The operating system and CPU architecture this runs on, as a registry row names them.
pub const HERE: (&str, &str) = (std::env::consts::OS, std::env::consts::ARCH);

/// What firmware writes where it was never told a value, which names nothing.
const PLACEHOLDERS: [&str; 7] = [
    "",
    "default string",
    "o.e.m.",
    "system manufacturer",
    "system product name",
    "system version",
    "to be filled by o.e.m.",
];

/// The environment variables that are driver settings, by the prefix each starts with.
///
/// Each can change what a GPU answers without anything else about the row changing -- `INTEL_DEBUG=nofc` turns Mesa's
/// Intel fast clears off, `VK_ICD_FILENAMES` picks the Vulkan driver, `__EGL_VENDOR_LIBRARY_FILENAMES` the vendor glvnd
/// loads for OpenGL, `WGPU_BACKEND` the API wgpu opens -- so each is as much a part of where a signature was seen as
/// the driver's version.
pub const DRIVER_SETTINGS: [&str; 24] = [
    "AMD_", "ANV_", "DRI_", "DXVK_", "EGL_", "GALLIUM_", "INTEL_", "IRIS_", "LIBGL_", "LP_", "MESA_", "METAL_", "MTL_",
    "MVK_", "NV_", "RADV_", "RUSTICL_", "VK_", "WGPU_", "ZINK_", "__EGL_", "__GLX_", "__GL_", "__NV_",
];

/// The driver settings among `vars`, as `NAME=value` in name order, separated by spaces; empty if there are none.
pub fn environment<Vars>(vars: Vars) -> String
where
    Vars: IntoIterator<Item = (String, String)>,
{
    let mut settings: Vec<String> = vars
        .into_iter()
        .filter(|(name, _)| DRIVER_SETTINGS.iter().any(|prefix| name.starts_with(prefix)))
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    settings.sort();
    settings.join(" ")
}

/// What stopped the machine being described.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MachineError {
    /// The environment could not be read.
    #[error("the environment could not be read: {0}")]
    Env(#[from] serde_env::Error),
    /// The machine's network interfaces could not be listed.
    #[error("the network interfaces could not be listed: {0}")]
    Networks(#[from] sysinfo::Error),
}

/// The fields a row takes from the machine a measurement ran on, each one known.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Machine {
    /// Each field's name beside its value.
    fields: BTreeMap<String, String>,
}

impl Machine {
    /// This machine, named `device` unless it is a GitHub Actions runner, which is named by its image instead.
    ///
    /// An empty `device` names the machine `GPU_PROBE_DEVICE` gives, and with neither, the make and model its system
    /// names, as [`detected_device`] reads them. A field whose value the system does not give is left out, as is
    /// `device` when nothing names one and this is no runner, and `environment` when no driver setting is in force.
    pub fn here(device: &str) -> Result<Self, MachineError> {
        let env = config::load()?;
        let date = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).date();
        // Neither naming one, the machine is named as its system names it.
        let named = if device.trim().is_empty() && env.gpu.probe_device.trim().is_empty() {
            detected_device()
        } else {
            device.to_owned()
        };
        let mut machine = Self::from_parts(&env, &named, &os_version(), &cpu_version(), &date.to_string());
        let settings = environment(
            std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?))),
        );
        if !settings.is_empty() {
            let _previous: Option<String> = machine.fields.insert("environment".to_owned(), settings);
        }
        Ok(machine)
    }

    /// The machine whose fields are exactly `fields`.
    #[must_use]
    pub fn with(fields: &[(&str, &str)]) -> Self {
        Self { fields: row(fields) }
    }

    /// The machine a runner's `env` describes, or `device` off a runner, else the device `env` names.
    ///
    /// It gives the system's `release`, its `cpu`, and the `date` beside the device.
    fn from_parts(env: &Config, device: &str, release: &str, cpu: &str, date: &str) -> Self {
        let runner = (!env.imageos.is_empty())
            .then(|| format!("GitHub Actions runner image {} {}", env.imageos, env.imageversion));
        let named = if device.trim().is_empty() {
            &env.gpu.probe_device
        } else {
            device
        };
        let device = runner.unwrap_or_else(|| named.to_owned());
        let github = &env.github;
        let source = if github.run_id.is_empty() {
            String::default()
        } else {
            format!(
                "{}/{}/actions/runs/{}",
                github.server_url, github.repository, github.run_id,
            )
        };
        let fields = [
            ("os_version", release),
            ("cpu_version", cpu),
            ("device", &device),
            ("date", date),
            ("source", &source),
        ];
        Self {
            fields: fields
                .into_iter()
                .map(|(field, value)| (field, value.trim()))
                .filter(|(_, value)| !value.is_empty())
                .map(|(field, value)| (field.to_owned(), value.to_owned()))
                .collect(),
        }
    }

    /// Each field this machine gives a row, its name beside its value.
    #[must_use]
    pub const fn fields(&self) -> &BTreeMap<String, String> {
        &self.fields
    }

    /// `row` with each of this machine's fields added, a field `row` gives already keeping its own value.
    #[must_use]
    pub fn row(&self, mut row: BTreeMap<String, String>) -> BTreeMap<String, String> {
        for (field, value) in &self.fields {
            let _kept: &mut String = row.entry(field.clone()).or_insert_with(|| value.clone());
        }
        row
    }

    /// The part of a label that names the machine.
    ///
    /// That is its `system`, that system's release and the CPU architecture `arch`, then the device, each where known.
    #[must_use]
    pub fn named(&self, system: &str, arch: &str) -> String {
        let field = |name: &str| self.fields.get(name).map_or("", String::as_str);
        let release = [system, field("os_version"), arch]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        [release.as_str(), field("device")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The operating system's release, as the registry writes it.
///
/// That is the distribution's name and version on Linux, where the name tells one distribution from another, and the
/// version alone elsewhere, where `os` already names the system.
fn os_version() -> String {
    let version = System::os_version().unwrap_or_default();
    if cfg!(target_os = "linux") {
        return [System::name().unwrap_or_default(), version].join(" ");
    }
    version
}

/// Whether `address` is one of this machine's own: a loopback address, or one its network interfaces hold.
pub fn is_own_address(address: IpAddr) -> Result<bool, MachineError> {
    let address = address.to_canonical();
    if address.is_loopback() {
        return Ok(true);
    }
    Ok(
        Networks::new_with_refreshed_list()?
            .values()
            .flat_map(sysinfo::NetworkData::ip_networks)
            .any(|network| network.addr == address),
    )
}

/// This machine's make and model as its system names it, or empty where it names none, read once.
///
/// macOS gives it through `system_profiler`, Linux through the DMI table firmware fills in, and Windows through the
/// BIOS key of its registry: [`mac_device`], [`dmi_device`] and [`windows_device`] read each.
#[must_use]
pub fn detected_device() -> String {
    static DETECTED: OnceLock<String> = OnceLock::new();
    DETECTED.get_or_init(read_device).clone()
}

/// The make and model macOS names, from `system_profiler`'s hardware overview.
#[cfg(target_os = "macos")]
fn read_device() -> String {
    Command::new("system_profiler")
        .args(["SPHardwareDataType", "-json"])
        .output_checked()
        .map_or_else(
            |_failed| String::default(),
            |output| mac_device(&String::from_utf8_lossy(&output.stdout)),
        )
}

/// The make and model Linux names, from the DMI table firmware fills in.
#[cfg(target_os = "linux")]
fn read_device() -> String {
    let field = |name: &str| fs_err::read_to_string(Path::new("/sys/class/dmi/id").join(name)).unwrap_or_default();
    dmi_device(&Dmi::new(
        &field("sys_vendor"),
        &field("product_name"),
        &field("product_version"),
        &field("board_vendor"),
        &field("board_name"),
    ))
}

/// The make and model Windows names, from the BIOS key of its registry.
#[cfg(windows)]
fn read_device() -> String {
    Command::new("reg")
        .args(["query", r"HKLM\HARDWARE\DESCRIPTION\System\BIOS"])
        .output_checked()
        .map_or_else(
            |_failed| String::default(),
            |output| windows_device(&String::from_utf8_lossy(&output.stdout)),
        )
}

/// No make and model, on a system with nowhere this reads one from.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn read_device() -> String {
    String::default()
}

/// The make and model in `profile`, the JSON `system_profiler SPHardwareDataType -json` prints.
///
/// An Apple silicon Mac is named by its chip then its name, `M5 Pro MacBook Pro`, as the registry names Macs: the name
/// alone is shared by every size and year. An Intel Mac, whose name the chip does not tell apart, is named with its
/// model identifier, `MacBook Pro (MacBookPro16,1)`. Empty where the JSON names no machine.
#[must_use]
pub fn mac_device(profile: &str) -> String {
    let overview = serde_json::from_str::<serde_json::Value>(profile).unwrap_or_default();
    let field = |name: &str| {
        overview
            .pointer(&format!("/SPHardwareDataType/0/{name}"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let name = field("machine_name");
    if name.is_empty() {
        return String::default();
    }
    if let Some(chip) = field("chip_type").strip_prefix("Apple ") {
        return format!("{chip} {name}");
    }
    let model = field("machine_model");
    if model.is_empty() {
        return name;
    }
    format!("{name} ({model})")
}

/// What the DMI table says of a machine, each field as the firmware gives it.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Dmi {
    /// Who made the system, `sys_vendor`.
    pub vendor: String,
    /// The system's product name, `product_name`.
    pub product: String,
    /// The product's version, `product_version`, where Lenovo puts the name it sells the machine by.
    pub version: String,
    /// Who made the motherboard, `board_vendor`.
    pub board_vendor: String,
    /// The motherboard's name, `board_name`, which names a machine built from parts.
    pub board: String,
}

impl Dmi {
    /// The table giving `vendor`, `product`, `version`, `board_vendor` and `board`, in the order the fields are named.
    #[must_use]
    pub fn new(vendor: &str, product: &str, version: &str, board_vendor: &str, board: &str) -> Self {
        Self {
            vendor: vendor.to_owned(),
            product: product.to_owned(),
            version: version.to_owned(),
            board_vendor: board_vendor.to_owned(),
            board: board.to_owned(),
        }
    }
}

/// The make and model `dmi` names: the maker's short name, then the product, `Dell Precision 5570`.
///
/// A Lenovo's product name is a part number, so its product version, `ThinkPad X1 Carbon Gen 9`, names it instead. A
/// machine built from parts, whose firmware leaves the system's fields as placeholders, is named by its motherboard,
/// `ASUS TUF H370-PRO GAMING`. Empty where nothing is named.
#[must_use]
pub fn dmi_device(dmi: &Dmi) -> String {
    let given = |text: &str| {
        let trimmed = text.trim();
        (!PLACEHOLDERS.contains(&trimmed.to_ascii_lowercase().as_str())).then(|| trimmed.to_owned())
    };
    let lenovo = maker(&dmi.vendor) == "Lenovo";
    let product = if lenovo { given(&dmi.version) } else { None }.or_else(|| given(&dmi.product));
    match (given(&dmi.vendor), product) {
        (Some(vendor), Some(product)) => made_by(&vendor, &product),
        (None, Some(product)) => product,
        (vendor, None) => match (given(&dmi.board_vendor).or(vendor), given(&dmi.board)) {
            (Some(board_vendor), Some(board)) => made_by(&board_vendor, &board),
            (None, Some(board)) => board,
            (Some(_) | None, None) => String::default(),
        },
    }
}

/// The make and model the output of `reg query HKLM\HARDWARE\DESCRIPTION\System\BIOS` names.
///
/// It reads the system's maker and product, then its motherboard's, as [`dmi_device`] does.
#[must_use]
pub fn windows_device(output: &str) -> String {
    let value = |name: &str| {
        output
            .lines()
            .find_map(|line| {
                let mut parts = line.trim().splitn(3, "    ");
                (parts.next() == Some(name)).then(|| parts.nth(1).unwrap_or_default().trim().to_owned())
            })
            .unwrap_or_default()
    };
    dmi_device(&Dmi::new(
        &value("SystemManufacturer"),
        &value("SystemProductName"),
        &value("SystemVersion"),
        &value("BaseBoardManufacturer"),
        &value("BaseBoardProduct"),
    ))
}

/// The short name a maker is known by, for the long one firmware gives: `Dell Inc.` is Dell.
fn maker(vendor: &str) -> String {
    let lower = vendor.trim().to_ascii_lowercase();
    let known = [
        ("asus", "ASUS"),
        ("dell", "Dell"),
        ("hewlett-packard", "HP"),
        ("hp", "HP"),
        ("lenovo", "Lenovo"),
        ("micro-star", "MSI"),
        ("gigabyte", "Gigabyte"),
    ];
    known
        .iter()
        .find(|(prefix, _)| lower.starts_with(prefix))
        .map_or_else(|| vendor.trim().to_owned(), |(_, short)| (*short).to_owned())
}

/// `product` beside its maker's short name, unless the product already starts with it.
fn made_by(vendor: &str, product: &str) -> String {
    let short = maker(vendor);
    if product.to_ascii_lowercase().starts_with(&short.to_ascii_lowercase()) {
        return product.to_owned();
    }
    format!("{short} {product}")
}

/// The CPU's model as the system names it, such as `Apple M5 Pro` or `AMD EPYC 7763 64-Core Processor`.
fn cpu_version() -> String {
    let refresh = RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing());
    System::new_with_specifics(refresh)
        .ok()
        .and_then(|system| system.cpus().first().map(|cpu| cpu.brand().to_owned()))
        .unwrap_or_default()
}
