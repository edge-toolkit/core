//! Puts the probe sets to this machine with no browser involved, to its GPU through wgpu and to its CPU.
//!
//! Each shader signature is checked against the one recorded for that hardware. A machine nobody has recorded still has
//! to answer every probe legally, and the same way twice; what it answered is printed, which is how its signature comes
//! to be recorded. The clears and fixed-function probes, which no shader compiler decides, have to be answered the same
//! way twice. Beside the signatures the test prints what the device says it is, read from the API it was opened through
//! rather than from what wgpu makes of it.
#![cfg(test)]

use std::sync::LazyLock;

use et_gpu_probe::native::{
    ApiMemory, Gpu, NativeError, NoApiMemory, NoCompute, VulkanHeap, WALK_RESOLUTION, Walk, backend_name,
    compute_shaders, gl_report_of, gl_versions, named_driver, runs_compute, vulkan_memory, walk_holding, walk_with,
};
use et_gpu_probe::{
    Answer, BLENDS, CLEARS, DRAWING_SETS, EVERY_SET, FILTERS, HOST, PROBE_COUNT, RASTERS, Signature, host,
};
use futures_executor::block_on;
use pretty_assertions::assert_eq;
use pretty_assertions::assert_ne;

/// One mebibyte, which the memory tests count in.
const MIB: u64 = 1 << 20_u32;

/// This machine's GPU, opened once and with the probe set compiled for it.
static GPU: LazyLock<Gpu> = LazyLock::new(|| block_on(Gpu::open()).unwrap());

/// Print `signature` beside the `hardware` it was measured on through `interface`.
///
/// Hardware the registry does not hold yet has no label to print, and its fingerprint is what gets it one.
fn report(interface: &str, hardware: &str, signature: &Signature) {
    println!("{interface} hardware: {hardware}");
    println!("{interface} fingerprint: {}", signature.fingerprint());
    println!("{interface} registry: {}", signature.identify().join(" | "));
    println!("{interface} traits: {}", signature.traits());
    for line in signature.describe() {
        println!("{interface} {line}");
    }
}

/// What this machine's CPU answers to the probe set.
fn cpu_signature() -> Signature {
    Signature::new(HOST, host().into_iter().map(Answer::Bits).collect())
}

#[test]
fn this_device_reports_itself_through_the_api_it_was_opened_through() {
    let device = GPU.report();
    for line in &device.lines {
        println!("device {line}");
    }
    // The line each backend's reader gives that only the API itself could have: a version, or Metal's architecture.
    let readers = [
        ("vulkan", "vulkan driver version: "),
        ("metal", "metal architecture: "),
        ("d3d12", "dxgi driver version: "),
    ];
    let reader = readers.iter().find(|reader| reader.0 == GPU.backend()).unwrap();
    assert!(device.lines.iter().any(|line| line.starts_with(reader.1)));
}

/// What `measure` answers on this machine's GPU, printed as measured through `interface`.
///
/// A second measurement has to answer the same way.
fn measured_twice<Measure, Pending>(interface: &str, measure: Measure) -> Signature
where
    Measure: Fn() -> Pending,
    Pending: Future<Output = Result<Signature, NativeError>>,
{
    let signature = block_on(measure()).unwrap();
    report(interface, &gpu_hardware(), &signature);
    assert_eq!(signature.fingerprint(), block_on(measure()).unwrap().fingerprint());
    signature
}

/// What the adapter behind this machine's GPU reports itself as: its name, driver and backend.
fn gpu_hardware() -> String {
    let info = GPU.info();
    format!(
        "{} | {} {} | {}",
        info.name, info.driver, info.driver_info, info.backend,
    )
}

/// This machine's operating system and CPU architecture, which a CPU signature is measured on.
fn cpu_hardware() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

#[test]
fn this_gpu_answers_every_clear_the_same_way_twice() {
    let signature = measured_twice("wgpu clear", || GPU.clear_signature());
    // Only rendering to rg11b10ufloat is optional, so only that clear may be refused.
    let refusable = usize::from(!GPU.renders_ufloat11());
    assert_eq!(signature.completed() + refusable, CLEARS.len());
}

#[test]
fn this_gpu_answers_every_fixed_function_probe_the_same_way_twice() {
    let signature = measured_twice("wgpu fixed-function", || GPU.fixed_function_signature());
    assert_eq!(signature.completed(), BLENDS.len() + FILTERS.len() + RASTERS.len());
}

#[test]
fn every_set_is_each_set_beside_the_interface_it_is_filed_under() {
    let sets = block_on(GPU.every_set());
    let interfaces: Vec<&str> = sets.iter().map(|(interface, _)| *interface).collect();
    assert_eq!(interfaces, EVERY_SET);
    // Each set is filed under the interface its signature was measured through, or that with `-split` after it.
    for (filed, outcome) in &sets {
        let measured = outcome.as_ref().unwrap().interface();
        assert!(
            *filed == measured || *filed == format!("{measured}-split"),
            "{filed} holds {measured}",
        );
    }
    let split = sets[0].1.as_ref().unwrap();
    assert_eq!(split.fingerprint(), block_on(GPU.signature()).unwrap().fingerprint());
    let fixed = sets[3].1.as_ref().unwrap();
    assert_eq!(fixed.completed(), BLENDS.len() + FILTERS.len() + RASTERS.len());
}

#[test]
fn this_gpu_answers_every_probe_legally_and_the_same_way_twice() {
    let signature = measured_twice("wgpu", || GPU.signature());
    println!("wgpu vendor id: {:#06x}", GPU.info().vendor);
    assert_eq!(signature.completed(), PROBE_COUNT);
    assert!(!signature.traits().contains("=other"));
}

#[test]
fn this_gpu_answers_the_combined_shader_legally_and_the_same_way_twice() {
    let signature = measured_twice("wgpu combined", || GPU.combined_signature());
    assert_eq!(signature.completed(), PROBE_COUNT);
    assert!(!signature.traits().contains("=other"));
}

#[test]
fn this_gpu_answers_the_f16_probes_the_same_way_twice_when_it_has_shader_f16() {
    // A device without shader-f16 compiles none of the set, so it refuses every probe.
    let answered = if GPU.computes_f16() { PROBE_COUNT } else { 0 };
    let split = measured_twice("wgpu f16", || GPU.f16_signature());
    assert_eq!(split.completed(), answered);
    let combined = measured_twice("wgpu f16 combined", || GPU.f16_combined_signature());
    assert_eq!(combined.completed(), answered);
}

// The platforms whose GPU and CPU each have a signature on record: an Apple GPU through Metal, llvmpipe through Vulkan
// and the Basic Render Driver through Direct3D 12. A machine of one of these platforms with hardware not yet on record
// fails here, and prints what it answered, which is what gets it recorded: the tests beside this one print the same,
// but a failing run cancels them before they finish.
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64"),
))]
#[test]
fn the_registry_has_seen_this_gpu_and_this_cpu_on_this_platform() {
    // An adapter that reports no vendor ID, as Metal's does, is held to its platform alone.
    let vendor = et_gpu_probe::GpuVendor::from_id(GPU.info().vendor);
    let gpu = block_on(GPU.signature()).unwrap();
    report("wgpu", &gpu_hardware(), &gpu);
    let cpu = cpu_signature();
    report(HOST, &cpu_hardware(), &cpu);
    let gpu_seen = gpu.seen().unwrap();
    assert!(gpu_seen.iter().any(|sighting| {
        sighting.is_here() && (vendor == et_gpu_probe::GpuVendor::Unknown || sighting.gpu == vendor)
    }));
    let cpu_seen = cpu.seen().unwrap();
    assert!(cpu_seen.iter().any(et_gpu_probe::Sighting::is_here));
}

#[test]
fn this_cpu_answers_every_probe_the_same_way_twice() {
    let signature = cpu_signature();
    report(HOST, &cpu_hardware(), &signature);

    assert_eq!(signature.fingerprint(), cpu_signature().fingerprint());
}

#[test]
fn every_adapter_opens_and_answers_the_probe_set() {
    let gpus = block_on(Gpu::open_all());
    assert!(!gpus.is_empty());
    for opened in &gpus {
        let gpu = opened.as_ref().unwrap();
        let info = gpu.info();
        println!(
            "adapter: {} ({:?}) through {}",
            info.name,
            info.device_type,
            gpu.backend(),
        );
        // A context that runs no compute shaders, as NVIDIA's EGL gives wgpu, says so for the shader probes, and still
        // answers the clears, which draw.
        match block_on(gpu.signature()) {
            Ok(signature) => assert_eq!(signature.completed(), PROBE_COUNT),
            Err(NativeError::Compute(reason)) => {
                println!("adapter runs no compute shaders: {reason}");
                assert_eq!(block_on(gpu.clear_signature()).unwrap().completed(), CLEARS.len());
            }
            Err(error) => panic!("{} would not answer: {error}", info.name),
        }
        // Vulkan names its driver, and OpenGL its vendor, for the row's `driver`.
        let versions = gpu.report().versions;
        println!("adapter versions: {versions:?}");
        if ["vulkan", "opengl", "opengl-es"].contains(&gpu.backend()) {
            assert!(versions.iter().any(|(field, _)| *field == "driver"), "{versions:?}");
        }
        // Each API the memory is read from gives it; OpenGL gives none. A software adapter may hold none of its own, as
        // WARP, the Microsoft Basic Render Driver, has no dedicated video memory beneath Direct3D 12.
        let memory = gpu.api_memory();
        println!("adapter memory: {memory:?}");
        if ["vulkan", "metal", "d3d12"].contains(&gpu.backend()) {
            let software = info.device_type == wgpu::DeviceType::Cpu;
            assert!(memory.unwrap().local > 0 || software, "{}", gpu.backend());
        }
    }
}

#[test]
fn a_context_without_compute_shaders_names_its_backend_and_version() {
    let reason = NoCompute::Context {
        backend: "opengl",
        version: "3.3.0 NVIDIA 580.178.04".to_owned(),
    };
    let error = NativeError::from(reason);
    assert_eq!(
        error.to_string(),
        "the device runs no compute shaders: opengl gives 3.3.0 NVIDIA 580.178.04",
    );
}

#[test]
fn a_device_opened_without_compute_shaders_says_so_and_still_draws() {
    let gpu = block_on(Gpu::open_without_compute(noop_adapter())).unwrap();
    for (interface, outcome) in block_on(gpu.every_set()) {
        let computes = !DRAWING_SETS.contains(&interface);
        match outcome {
            Err(NativeError::Compute(reason)) => {
                assert!(computes, "{interface}");
                let not_asked = NoCompute::NotAsked {
                    adapter: "noop wgpu backend".to_owned(),
                };
                assert_eq!(reason, not_asked);
                assert_eq!(reason.to_string(), "noop wgpu backend was opened without them");
            }
            other => assert!(
                !computes,
                "{interface}: {:?}",
                other.map(|signature| signature.completed()),
            ),
        }
    }
}

#[test]
fn the_opengl_backend_is_named_by_the_api_its_context_gives() {
    assert_eq!(
        backend_name(wgpu::Backend::Gl, "4.6 (Core Profile) Mesa 26.1.6"),
        "opengl",
    );
    assert_eq!(
        backend_name(wgpu::Backend::Gl, "OpenGL ES 3.2 Mesa 26.1.6"),
        "opengl-es",
    );
    assert_eq!(backend_name(wgpu::Backend::Vulkan, "OpenGL ES 3.2"), "vulkan");
    assert_eq!(backend_name(wgpu::Backend::Noop, ""), "unknown");
}

#[test]
fn an_opengl_version_string_gives_the_api_and_driver_versions() {
    let owned = |pairs: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
        pairs
            .iter()
            .map(|(field, value)| (*field, (*value).to_owned()))
            .collect()
    };
    assert_eq!(
        gl_versions("4.6 (Core Profile) Mesa 26.1.6-1pop0"),
        owned(&[
            ("api_version", "OpenGL 4.6"),
            ("driver_version", "(Core Profile) Mesa 26.1.6-1pop0"),
        ]),
    );
    assert_eq!(
        gl_versions("OpenGL ES 3.2 Mesa 26.1.6"),
        owned(&[("api_version", "OpenGL ES 3.2"), ("driver_version", "Mesa 26.1.6")]),
    );
    assert_eq!(
        gl_versions("3.3.0 NVIDIA 580.178.04"),
        owned(&[("api_version", "OpenGL 3.3.0"), ("driver_version", "NVIDIA 580.178.04")]),
    );
    assert_eq!(gl_versions("3.3"), owned(&[("api_version", "OpenGL 3.3")]));
    assert_eq!(gl_versions("3.3 "), owned(&[("api_version", "OpenGL 3.3")]));
}

#[test]
fn what_opengl_says_is_reported_with_its_vendor_as_the_driver() {
    let report = gl_report_of("Mesa", "4.6 (Core Profile) Mesa 26.1.6");
    assert_eq!(
        report.lines,
        ["gl vendor: Mesa", "gl version: 4.6 (Core Profile) Mesa 26.1.6"],
    );
    let versions = [
        ("driver", "Mesa".to_owned()),
        ("api_version", "OpenGL 4.6".to_owned()),
        ("driver_version", "(Core Profile) Mesa 26.1.6".to_owned()),
    ];
    assert_eq!(report.versions, versions);
}

#[test]
fn a_driver_naming_nothing_is_not_recorded() {
    assert_eq!(named_driver(String::new()), []);
    assert_eq!(named_driver("?".to_owned()), []);
    assert_eq!(named_driver("NVIDIA".to_owned()), [("driver", "NVIDIA".to_owned())]);
}

#[test]
fn compute_shaders_run_from_opengl_4_3_and_opengl_es_3_1() {
    let all = wgpu::DownlevelFlags::all();
    let opengl = wgpu::Backend::Gl;
    assert!(runs_compute(opengl, all, "4.6 (Core Profile) Mesa 26.1.6"));
    assert!(runs_compute(opengl, all, "4.3.0 NVIDIA 580.178.04"));
    assert!(!runs_compute(opengl, all, "3.3.0 NVIDIA 580.178.04"));
    assert!(!runs_compute(opengl, all, "4.2 Mesa"));
    assert!(runs_compute(opengl, all, "OpenGL ES 3.1 Mesa 26.1.6"));
    assert!(!runs_compute(opengl, all, "OpenGL ES 3.0 Mesa 26.1.6"));
    // A version this cannot read leaves the flags to decide.
    assert!(runs_compute(opengl, all, "an unknown version"));
    assert!(runs_compute(wgpu::Backend::Vulkan, all, "3.3"));
    let without = wgpu::DownlevelFlags::all() - wgpu::DownlevelFlags::COMPUTE_SHADERS;
    assert!(!runs_compute(wgpu::Backend::Vulkan, without, ""));
}

#[test]
fn a_context_without_compute_shaders_is_opened_with_its_reason() {
    let all = wgpu::DownlevelFlags::all();
    assert_eq!(compute_shaders(wgpu::Backend::Metal, all, ""), Ok(()));
    let reason = NoCompute::Context {
        backend: "opengl",
        version: "3.3.0 NVIDIA 580.178.04".to_owned(),
    };
    assert_eq!(
        compute_shaders(wgpu::Backend::Gl, all, "3.3.0 NVIDIA 580.178.04"),
        Err(reason),
    );
}

#[test]
fn an_adapter_no_graphics_api_stands_behind_reports_only_what_wgpu_says() {
    // wgpu's no-op backend is on every platform and has no Vulkan, Metal, Direct3D 12 or OpenGL side, so the report
    // reads none of those APIs: what each reader does for an adapter opened through another API than its own.
    let gpu = block_on(Gpu::open_adapter(noop_adapter())).unwrap();
    assert_eq!(gpu.info().backend, wgpu::Backend::Noop);
    let report = gpu.report();
    assert_ne!(report.lines.len(), 0);
    for api in ["vulkan", "metal", "dxgi", "gl "] {
        assert!(
            !report.lines.iter().any(|line| line.starts_with(api)),
            "{api} in {:?}",
            report.lines,
        );
    }
    // wgpu is the whole of the no-op backend, its driver too, and there is no API beneath it to give a version.
    assert_eq!(report.versions, [("driver", "wgpu".to_owned())]);
}

/// The adapter of wgpu's no-op backend, which every platform has.
fn noop_adapter() -> wgpu::Adapter {
    let descriptor = wgpu::InstanceDescriptor {
        backends: wgpu::Backends::NOOP,
        backend_options: wgpu::BackendOptions {
            noop: wgpu::NoopBackendOptions { enable: true },
            ..wgpu::BackendOptions::default()
        },
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    };
    let instance = wgpu::Instance::new(descriptor);
    block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap()
}

/// The adapter wgpu prefers for `power_preference`, opened.
#[cfg_attr(
    not(all(target_os = "macos", target_arch = "aarch64")),
    expect(
        clippy::single_call_fn,
        reason = "its second caller compares both preferences on Apple silicon alone",
    )
)]
fn preferring(power_preference: wgpu::PowerPreference) -> Gpu {
    let options = wgpu::RequestAdapterOptions {
        power_preference,
        ..wgpu::RequestAdapterOptions::default()
    };
    let gpu = block_on(Gpu::open_with(&options)).unwrap();
    println!("{power_preference:?}: {} through {}", gpu.info().name, gpu.backend());
    gpu
}

#[test]
fn the_adapter_preferred_for_each_power_preference_opens_and_answers_the_probe_set() {
    for power_preference in [wgpu::PowerPreference::HighPerformance, wgpu::PowerPreference::LowPower] {
        let gpu = preferring(power_preference);
        assert_eq!(block_on(gpu.signature()).unwrap().completed(), PROBE_COUNT);
    }
}

/// An Apple silicon Mac has one GPU, so either power preference is given it, and every set answers alike through both.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn both_power_preferences_answer_every_set_the_same_on_apple_silicon() {
    let answers = [wgpu::PowerPreference::HighPerformance, wgpu::PowerPreference::LowPower].map(|power_preference| {
        let gpu = preferring(power_preference);
        let sets = block_on(gpu.every_set()).map(|(interface, set)| (interface, set.unwrap().fingerprint()));
        (gpu.info().name, sets)
    });
    assert_eq!(answers[0], answers[1]);
}

#[cfg(not(target_vendor = "apple"))]
#[test]
fn a_vulkan_driver_version_is_read_in_its_vendors_encoding() {
    use et_gpu_probe::native::{vulkan_api_version, vulkan_driver_version};

    // NVIDIA 580.95.5.0, packed 10.8.8.6 bits.
    assert_eq!(vulkan_driver_version(0x10de, 0x9117_c140, false), "580.95.5.0");
    // Intel's Windows driver 101.130, packed 18.14 bits, but the API layout on Linux, where Mesa drives it.
    assert_eq!(vulkan_driver_version(0x8086, 0x0019_4082, true), "101.130");
    assert_eq!(vulkan_driver_version(0x8086, 0x0680_1006, false), "26.1.6");
    // AMD packs its driver version as the API version is, on every platform.
    assert_eq!(vulkan_driver_version(0x1002, 0x0080_2000, true), "2.2.0");
    assert_eq!(vulkan_api_version(0x0040_6162), "1.6.354");
    assert_eq!(vulkan_api_version(0x2040_6162), "1.6.354 (variant 1)");
}

/// An Intel Mac's GPU gives Metal no architecture, which the report names as none rather than failing over.
///
/// Apple's own GPUs name theirs, which the device report above reads from this machine's device.
#[cfg(target_vendor = "apple")]
#[test]
fn a_metal_device_giving_no_architecture_is_reported_as_none() {
    assert_eq!(et_gpu_probe::native::metal_architecture_name(None), "none");
}

/// The fields of `memory`, so one can be compared whole.
fn memory_fields(memory: ApiMemory) -> (&'static str, u64, u64, bool) {
    (memory.api, memory.local, memory.budget, memory.unified)
}

#[test]
fn a_discrete_gpus_vulkan_heaps_give_its_own_memory_beside_the_systems() {
    // An RTX A1000 Laptop GPU's heaps, under NVIDIA's 595.104.02 driver on Pop!_OS 24.04.
    let heaps = [
        VulkanHeap::new(4096 * MIB, 3761 * MIB, true),
        VulkanHeap::new(23819 * MIB, 23819 * MIB, false),
    ];
    assert_eq!(
        memory_fields(vulkan_memory(&heaps)),
        ("vulkan", 4096 * MIB, 3761 * MIB, false),
    );
}

#[test]
fn a_unified_gpus_vulkan_heap_is_a_share_of_the_systems_memory() {
    // A GB10's one heap, under NVIDIA's 580.178.04 driver on a DGX Spark.
    let heaps = [VulkanHeap::new(93456 * MIB, 93456 * MIB, true)];
    assert_eq!(
        memory_fields(vulkan_memory(&heaps)),
        ("vulkan", 93456 * MIB, 93456 * MIB, true),
    );
}

#[test]
fn a_vulkan_heap_with_no_budget_is_budgeted_at_its_size() {
    let heaps = [
        VulkanHeap::new(2048 * MIB, 0, true),
        VulkanHeap::new(1024 * MIB, 512 * MIB, true),
    ];
    assert_eq!(
        memory_fields(vulkan_memory(&heaps)),
        ("vulkan", 3072 * MIB, 2560 * MIB, true),
    );
}

/// What a held walk gives back: how far it reached, the sizes it held, and the steps it reported.
type HeldWalk = (Walk, Vec<u64>, Vec<(u64, usize)>);

/// A held walk over a fake device, for the walk tests.
///
/// `available` is the bytes the device has and `fail_at` a request size that fails outright (0 for none). Gives back
/// the walk, the sizes it held, and the steps it reported, or the failure that ended it.
fn held_walk_over(cap: u64, available: u64, fail_at: u64) -> Result<HeldWalk, &'static str> {
    let taken = std::cell::Cell::new(0_u64);
    let allocate = |size: u64| {
        let after = taken.get().saturating_add(size);
        let fits = after <= available;
        if fits {
            taken.set(after);
        }
        let outcome = match size {
            failing if failing == fail_at => Err("the device was lost"),
            _ if fits => Ok(Ok(size)),
            _ => Ok(Err("out of memory")),
        };
        std::future::ready(outcome)
    };
    let mut steps = Vec::new();
    let (walk, sizes, _reason) = block_on(walk_holding(cap, 256 * MIB, allocate, |bytes, count| {
        steps.push((bytes, count));
    }))?;
    Ok((walk, sizes, steps))
}

/// The walk [`held_walk_over`] makes, keeping only how far it reached.
fn walk_over(cap: u64, available: u64, fail_at: u64) -> Result<Walk, &'static str> {
    held_walk_over(cap, available, fail_at).map(|(walk, _held, _steps)| walk)
}

#[test]
fn a_walk_stops_within_its_resolution_of_where_the_device_refuses() {
    let walk = walk_over(u64::MAX, 3440 * MIB + 5 * MIB, 0).unwrap();
    assert_eq!((walk.bytes, walk.refused), (3440 * MIB, true));
}

#[test]
fn a_walk_stops_at_its_cap_without_being_refused() {
    let walk = walk_over(1000 * MIB + 3, u64::MAX, 0).unwrap();
    // The cap is not a whole number of the walk's 16 MiB resolution, so the walk stops at the last one below it.
    assert_eq!(WALK_RESOLUTION, 16 * MIB);
    assert_eq!((walk.bytes, walk.refused), (992 * MIB, false));
}

#[test]
fn a_walk_ends_with_the_failure_of_an_allocation() {
    assert_eq!(walk_over(u64::MAX, u64::MAX, 256 * MIB), Err("the device was lost"));
}

/// The held walk [`held_walk_over`] makes with nothing failing.
fn walk_holding_over(cap: u64, available: u64) -> HeldWalk {
    held_walk_over(cap, available, 0).unwrap()
}

#[test]
fn a_held_walk_gives_back_its_buffers_and_reports_each_step() {
    // Three 256 MiB buffers fit; the fourth is refused, so the walk halves to the resolution and stops, refused.
    let (walk, held, steps) = walk_holding_over(u64::MAX, 3 * 256 * MIB);
    assert_eq!((walk.bytes, walk.refused), (768 * MIB, true));
    // Every buffer it held is given back, beside the running total it reported one step at a time.
    assert_eq!(held, vec![256 * MIB, 256 * MIB, 256 * MIB]);
    assert_eq!(steps, vec![(256 * MIB, 1), (512 * MIB, 2), (768 * MIB, 3)]);
}

#[test]
fn a_held_walk_stopping_at_its_cap_still_gives_back_its_buffers() {
    // Nothing is refused; the walk stops at the cap, having filled it to the last whole resolution with a short final
    // buffer, and still hands back everything it held.
    let (walk, held, steps) = walk_holding_over(1000 * MIB, u64::MAX);
    assert_eq!((walk.bytes, walk.refused), (992 * MIB, false));
    assert_eq!(held, vec![256 * MIB, 256 * MIB, 256 * MIB, 224 * MIB]);
    assert_eq!(steps.len(), held.len());
}

#[test]
fn walk_with_runs_the_walk_and_keeps_nothing() {
    // walk_with is walk_holding that frees what it held and reports no steps: a walk that always fits stops at its cap.
    let allocate = |size: u64| std::future::ready(Ok::<Result<u64, &'static str>, &'static str>(Ok(size)));
    let walk = block_on(walk_with(32 * MIB, 16 * MIB, allocate)).unwrap();
    assert_eq!((walk.bytes, walk.refused), (32 * MIB, false));
}

#[test]
fn a_refused_walk_carries_the_devices_reason_for_refusing() {
    // The reason the stopping refusal carried is handed back beside the walk, so a caller can show why it stopped
    // rather than only that it did. A walk that stops at its cap carries none.
    let refuse = |size: u64| {
        let outcome: Result<Result<u64, &str>, &str> = Ok(if size <= WALK_RESOLUTION {
            Err("out of memory")
        } else {
            Ok(size)
        });
        std::future::ready(outcome)
    };
    let (walk, _held, reason) = block_on(walk_holding(u64::MAX, WALK_RESOLUTION, refuse, |_bytes, _count| {})).unwrap();
    assert!(walk.refused);
    assert_eq!(reason.as_deref(), Some("out of memory"));
}

#[test]
fn this_gpus_api_says_how_much_memory_it_has() {
    let memory = GPU.api_memory();
    println!("api memory: {memory:?}");
    // OpenGL is read for no memory size, so a GPU wgpu opened through it gives none.
    if !["vulkan", "metal", "d3d12"].contains(&GPU.backend()) {
        assert_eq!(memory.unwrap_err().backend, GPU.backend());
        return;
    }
    let memory = memory.unwrap();
    // A software adapter may hold none of its own, as WARP, the Microsoft Basic Render Driver, has no dedicated video
    // memory beneath Direct3D 12.
    let software = GPU.info().device_type == wgpu::DeviceType::Cpu;
    assert!(software || memory.local > 0 && memory.budget > 0, "{memory:?}");
    // Apple's GPUs are unified, and Metal is the API that says so on every Mac but one with a discrete GPU.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!((memory.api, memory.unified), ("metal", true));
}

#[test]
fn an_adapter_no_graphics_api_stands_behind_gives_no_memory_size() {
    let gpu = block_on(Gpu::open_adapter(noop_adapter())).unwrap();
    let error: NoApiMemory = gpu.api_memory().unwrap_err();
    assert_eq!(error.backend, "unknown");
    assert_eq!(error.to_string(), "unknown gives no memory size beneath wgpu");
}

#[test]
fn this_gpu_holds_what_a_capped_walk_allocates() {
    let walk = block_on(GPU.walk_memory(512 * MIB)).unwrap();
    assert_eq!((walk.bytes, walk.refused), (512 * MIB, false));
}

#[test]
fn this_gpu_holds_what_a_fill_allocates_and_reports_each_step() {
    let mut steps: Vec<(u64, usize)> = Vec::new();
    let fill = block_on(GPU.fill_memory(512 * MIB, false, |bytes, count| {
        steps.push((bytes, count));
    }))
    .unwrap();
    // The fill holds what it allocated and says so three ways: its walk, and its byte and buffer counts.
    assert_eq!((fill.bytes(), fill.refused()), (512 * MIB, false));
    // A fill that reaches its cap was not refused, so it carries no reason for refusing.
    assert_eq!(fill.reason(), None);
    let walk = fill.walk();
    assert_eq!((walk.bytes, walk.refused), (512 * MIB, false));
    // One step is reported per buffer held, the last of them the whole fill.
    assert_eq!(fill.buffers(), steps.len());
    assert_eq!(steps.last(), Some(&(512 * MIB, fill.buffers())));
}

#[test]
fn this_gpu_fills_with_non_compressible_data() {
    // A dirty fill runs a compute pass that writes non-compressible data into each buffer rather than clearing it to
    // zeros; it still holds what it took, in buffers capped at the storage-binding limit.
    let mut steps: Vec<(u64, usize)> = Vec::new();
    let fill = block_on(GPU.fill_memory(256 * MIB, true, |bytes, count| {
        steps.push((bytes, count));
    }))
    .unwrap();
    assert_eq!((fill.bytes(), fill.refused()), (256 * MIB, false));
    assert_eq!(fill.buffers(), steps.len());
    assert!(fill.buffers() >= 1);
}

#[test]
fn a_dirty_fill_on_a_device_without_compute_shaders_says_so() {
    // A device opened without compute shaders cannot run a dirty fill's compute pass.
    // It refuses the dirty fill rather than failing as it builds a pipeline it cannot.
    let gpu = block_on(Gpu::open_without_compute(noop_adapter())).unwrap();
    let not_asked = NoCompute::NotAsked {
        adapter: "noop wgpu backend".to_owned(),
    };
    let refused = block_on(gpu.fill_memory(256 * MIB, true, |_bytes, _count| {}));
    assert!(matches!(refused, Err(NativeError::Compute(reason)) if reason == not_asked));
}

#[test]
fn a_dirty_fill_on_the_noop_backend_runs_its_compute_pass() {
    // The no-op backend runs compute shaders, so a dirty fill compiles and runs its compute pass rather than being
    // refused. It is on every platform, so this exercises the compute side of a dirty fill where a runner has no
    // GPU of its own; the no-op device refuses nothing, so the fill holds the whole cap.
    let gpu = block_on(Gpu::open_adapter(noop_adapter())).unwrap();
    let fill = block_on(gpu.fill_memory(256 * MIB, true, |_bytes, _count| {})).unwrap();
    assert_eq!((fill.bytes(), fill.refused()), (256 * MIB, false));
}
