//! GPU memory exhaustion harness: the uncapped twin of the probe's capped walk.
//!
//! The probe's `Gpu::walk_memory` walks GPU allocations under a cap and frees everything the moment the walk ends. This
//! harness instead removes the cap and holds every buffer, to answer a different question: can an uncapped wgpu/WebGPU
//! allocation walk exhaust a machine's GPU memory, and on unified memory its system memory, until the machine becomes
//! unusable? It keeps asking for buffers, halving the chunk each time the device refuses, holds every one so the next
//! allocation is that much closer to the ceiling, and then waits so the pressure stays applied while the machine is
//! watched from outside.
//!
//! The crate's dev build pins a no-op wgpu, so the real backends are reached only with the `native` feature on, through
//! `cargo run --release --features native --example oom`.
//!
//! On Linux the DRM render node must be readable by the running user; a seatless SSH session is not granted it by
//! default (setfacl -m u:<user>:rw /dev/dri/renderD128).
//!
//! Findings (2026-11): neither an RTX A1000 Laptop GPU nor a GB10 could be driven to a slowdown. On the A1000 the
//! walk fills the discrete GPU's VRAM, but the desktop compositor runs on the Intel iGPU, which isolates the seat from
//! it. On the GB10, where GPU memory is system RAM, the NVIDIA driver caps the Vulkan heap at ~93 GiB of the 121 GiB
//! present, leaving a RAM reserve the walk cannot reach. The walk's cap is a courtesy to a well-behaved host; what
//! bounds the damage is the driver, not the cap.
#![expect(
    clippy::print_stderr,
    clippy::single_call_fn,
    clippy::use_debug,
    reason = "a demonstration harness with named steps that prints its progress and the adapter to the terminal",
)]

use std::error::Error;
use std::io::stdin;
use std::time::{Duration, Instant};

use futures_channel::oneshot;
use futures_executor::block_on;

/// One mebibyte.
const MIB: u64 = 1 << 20_u32;

/// One gibibyte, the size of the first buffer the walk asks for.
const GIB: u64 = 1 << 30_u32;

/// The number of bit positions MiB is above bytes, so a byte count shifts right by this to read in MiB.
const MIB_SHIFT: u32 = 20;

/// The smallest buffer the walk tries, so it stops within this many bytes of where the device refuses.
const RESOLUTION: u64 = 16 * MIB;

/// How long to wait for each clear to finish before giving up on the device.
const TIMEOUT: Duration = Duration::from_secs(30);

fn main() -> Result<(), Box<dyn Error>> {
    block_on(run())
}

/// Open the highest-performance GPU, fill it, hold the memory, and wait until a line arrives on stdin to release it.
async fn run() -> Result<(), Box<dyn Error>> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..wgpu::RequestAdapterOptions::default()
        })
        .await?;
    let info = adapter.get_info();
    eprintln!("adapter: {} ({:?}) {}", info.name, info.backend, info.driver_info);

    // Raise only the per-buffer and per-binding ceilings to the adapter's own maxima, so one buffer can be as large as
    // the device allows; every other limit stays at the default.
    let max = adapter.limits();
    let limits = wgpu::Limits {
        max_buffer_size: max.max_buffer_size,
        max_storage_buffer_binding_size: max.max_storage_buffer_binding_size,
        ..wgpu::Limits::default()
    };
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("gpu-probe oom harness"),
            required_features: wgpu::Features::empty(),
            required_limits: limits,
            ..wgpu::DeviceDescriptor::default()
        })
        .await?;

    // Every buffer is held until the harness exits, which is what makes the next one refuse.
    let mut held: Vec<wgpu::Buffer> = Vec::new();
    let mut bytes: u64 = 0;
    let mut chunk = GIB;
    let started = Instant::now();
    loop {
        let size = chunk;
        match allocate(&device, &queue, size).await? {
            Ok(buffer) => {
                held.push(buffer);
                bytes = bytes.saturating_add(size);
                eprintln!(
                    "held {} buffers, {} MiB ({:.1}s)",
                    held.len(),
                    bytes >> MIB_SHIFT,
                    started.elapsed().as_secs_f64(),
                );
            }
            Err(_refused) if size <= RESOLUTION => break,
            Err(_refused) => chunk = (size >> 1_u32).max(RESOLUTION),
        }
    }

    eprintln!(
        "device refused past {} MiB in {} buffers; holding. Press Enter (or send EOF) to release.",
        bytes >> MIB_SHIFT,
        held.len(),
    );
    let mut line = String::default();
    let _read: usize = stdin().read_line(&mut line)?;
    Ok(())
}

/// A buffer of `size` bytes, cleared so that it is backed by memory, or the device's refusal.
///
/// This mirrors the probe's own `allocate`: the out-of-memory scope spans create, clear and submit; a validation scope
/// nested inside it catches the clear's follow-on error of a buffer the device refused; both scopes are popped before
/// either is awaited, so neither guard is held across an await; and the clear is waited for so the memory is backed
/// before the next buffer is asked for.
async fn allocate(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: u64,
) -> Result<Result<wgpu::Buffer, wgpu::Error>, Box<dyn Error>> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("oom walk"),
        size,
        usage,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.clear_buffer(&buffer, 0, None);
    let _submission: wgpu::SubmissionIndex = queue.submit([encoder.finish()]);
    let (done, finished) = oneshot::channel::<()>();
    queue.on_submitted_work_done(move || {
        let _sent: Result<(), ()> = done.send(());
    });
    let _status: wgpu::PollStatus = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(TIMEOUT),
    })?;
    let invalid = validation.pop();
    let refused = memory.pop();
    finished.await.or(Err("device lost while allocating"))?;
    let (invalid, refused) = (invalid.await, refused.await);
    Ok(refused.or(invalid).map_or(Ok(buffer), Err))
}
