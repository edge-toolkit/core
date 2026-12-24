# Changelog

All notable changes to this project are recorded here, one section per version tag. The format follows Keep a
Changelog 1.1.0.

## [Unreleased]

### Added

- The Edge Toolkit app (`app/`), a Flutter app for macOS, iOS, Android, Windows and Linux, built with the opt-in
  `app` mise env. It lends the device's hardware and the hub to the app modules compiled into it, Airscope
  (`modules/app/airscope`) the first, through `et_app_host` (`libs/dart-app-host`), an evolving interface that is not
  published yet. It also runs a hub's own modules: WASI components on `et-ws-wasi-runner`, bridged over a C ABI on
  every platform it is built for, and browser modules in a WebView, each picked from the modules the hub lists for
  its runner or named at launch with `--wasi` and `--web`. On Windows it builds with no Visual Studio
  installed, administrator rights or Developer Mode; on Linux it needs the GTK 3 and WebKitGTK 4.1 development
  packages, which `mise -E app bootstrap packages apply` installs.
- `et-ws-wasi-runner` gains `run_module_with_stdio` and `HostState::with_stdio`, which send a guest's standard output
  and error to streams the host reads, through `GuestStdio`, rather than the runner's own.
- `et_path::Filename`, one file's name, which only a name `et_sanitise::is_plain_name` accepts can become.
- Filing a GPU probe sighting that differs from a registry row only in a release outside its `browser_version` range
  widens that row, through `gpu-probe-fold`, `gpu-probe` and the probe server's `/register` alike, unless another
  entry records a release inside the widened range answering otherwise. `registry::Outcome` gains `Widened`.
  `gpu-probe-fold` also compacts what is already filed, through `RegistryTree::compact`: rows that differ only in a
  release become one range, a row another row of its entry records is dropped, and entries withholding an interface
  for the same reason are merged into one. `registry::Outcome` gains `Merged` and `Deduplicated`.
- **Breaking:** a `canvas-browserleaks` signature records `pixels`, the hash of the canvas's values, beside `md5`,
  the hash of its PNG: `et-gpu-probe`'s `CANVAS_BROWSERLEAKS_RESULTS` names both, and a file of submissions gives
  both values on that interface's line. Firefox 161 encodes the same pixels as other PNG bytes from one session to the
  next, so results differing only in `md5`, giving the same `pixels`, are matched as one answer where the entry
  records that browser already; an entry recorded with no `pixels` is matched by its `md5` alone.
- **Breaking:** a withheld interface is matched to a registry entry by its `reason` rather than its `label`, in
  `et-gpu-probe-server` and the probe page alike, so a submission whose label differs is a sighting of the entry
  giving the same reason.
- `et-gpu-probe-server` names the machine it runs on as its system does, through `machine::detected_device`:
  `system_profiler` on macOS, the DMI table on Linux, the BIOS registry key on Windows. `gpu-probe` rows carry it
  where neither `--device` nor `GPU_PROBE_DEVICE` names one. The server's new `/machine` route gives it, with the
  system's release, the CPU and its cores, to a probe page whose request comes from one of the server's own addresses,
  and the page fills them in.
- `et-gpu-probe` says how much memory a GPU has, two ways. `native::Gpu::api_memory` reads it from the API beneath
  wgpu -- Vulkan's device-local heaps and their `VK_EXT_memory_budget` budget, Metal's recommended working set, or
  DXGI's dedicated video memory -- and says whether it is unified with the system's. `native::Gpu::walk_memory`
  allocates buffers until the device refuses, up to a cap, which needs nothing beneath WebGPU; `native::walk_with`
  is that walk over any allocator.
- The `gpu-probe` workflow measures the GPU probe sets on every free GitHub-hosted runner image: wgpu and the CPU
  through `gpu-probe`, the probes behind `wasi:nn`, and the six WebGPU sets through Deno, as the graphics-info module
  now measures them. Its `gpu-probe-submitted` artifact holds a file of submissions per runner for the registry.
- `gpu-probe` records the system's release, the CPU's model, the day, and the wgpu and build target in each row, names
  a GitHub Actions runner by its image and links its run, takes `--device`, and with `--into <dir>` writes a file of
  submissions instead of adding to the registry. `et-gpu-probe-server` gains `machine::Machine`, `submitted::write`
  and `submitted::propose_where_asked`, which writes where `GPU_PROBE_INTO` names a directory, and `et-gpu-probe`
  gains `native::Gpu::every_set`.
- A GPU probe registry row may record `driver`, the driver's own name as the graphics API gives it, since `backend`
  names only the API and one GPU can be reached through several drivers of one, and `environment`, the driver
  settings in force, such as `INTEL_DEBUG=nofc`. A sighting under other settings, or none, is a row of its own.
  `gpu-probe` fills both, and the probe page takes `?environment=`. `et-gpu-probe`'s `Gpu::open_all` opens OpenGL
  adapters too, on every platform but Apple's, and `Gpu::report` gives each driver: Vulkan's `driverName`, and
  OpenGL's `GL_VENDOR` beside the API and driver versions its `GL_VERSION` gives, which `gl_versions` splits.
  `backend_name` names an OpenGL ES context `opengl-es`.
- `et-gpu-probe` opens a device that runs no compute shaders, as `runs_compute` judges it, or as
  `Gpu::open_without_compute` asks, without the shader probe sets, which then answer `NativeError::Compute` while the
  clears and fixed-function probes still answer. `gpu-probe` records every set an adapter answered, rather than none
  when one set fails, and says which it could not.
- **Breaking:** `mise run bench` records every GPU it can open. `<machine>-<os>.yaml` keeps the benchmarks no GPU
  runs and lists the adapters opened, and each GPU's benchmarks go to `<machine>-<gpu>-<os>.yaml`, whose `gpu` names
  the adapter and its backend, keyed by the benchmark alone, such as `gpus/signature`. The results already recorded
  are split the same way, and the bench workflow compares every one of a runner's files and fails a run that opened
  no GPU adapter. A results file holding one GPU's benchmarks under the machine's name alone no longer
  passes the bench results policy.
- `et-ws-server` answers `GET /info` with how it was built: crate name, version, `rustc` version, target triple,
  cargo profile and enabled features, so an operator can tell which release and service set a hub is running. The
  REST spec and the generated Rust and Python clients gain the route and its `BuildInfo` schema.
- `et-rest-client`'s new `mock` feature adds the `mock` module, a typed `httpmock` extension generated from the same
  spec as the client. `MockServerExt` gives `httpmock::MockServer` one method per REST operation, whose `when`/`then`
  builders take that operation's parameters and response types, so a test of a REST consumer can stand in for the
  hub.
- The `graphics-info` module tells GPUs apart by their arithmetic. It puts sixteen expressions to the WebGPU device,
  each as a compute shader of its own so that a device refusing one still answers the rest, and its `info_detected`
  event gains a `gpu_numeric_probe` object: how many probes were answered, how many were not correctly rounded, which
  of two legal answers the device gave where there are two, a fingerprint of every result, and the known GPU that
  answers the same way. The probe set, its shaders and correctly rounded answers are the new `et-gpu-probe` crate,
  which drives no GPU itself. Its `host` answers the probes on the CPU, and its `HOST` and `WASI_NN` name the
  interfaces a signature is measured through with no browser. The module's `gpu.renderer` now falls back to WebGL's
  renderer string where a browser blanks the WebGPU adapter's.
- `et-gpu-probe` probes the GPU where no shader compiler decides the answer. `CLEARS` clears a target of a given
  `Format` to a value with no shader at all, so the driver or output stage converts it, and the fixed-function set --
  `BLENDS`, `FILTERS` and `RASTERS` -- reads back what the blend unit, texture unit and rasterizer computed: rounding,
  filter-weight bits and sub-pixel snapping. Each has its WGSL, its exact answer, and its own interface,
  `WEBGPU_CLEAR` and `WEBGPU_FIXED_FUNCTION`, under which `Signature` reads it. A registry row may now record the
  `driver_version` and `api_version` the graphics API itself reports.
- `et-gpu-probe` puts its shader probes again in half precision through WebGPU's `shader-f16` feature, where GPUs
  differ more than in `f32`: hardware `f16`, `f16` widened to `f32`, flushed subnormals. `f16_shaders`,
  `f16_combined_shader`, `f16_reference` and `F16_INPUTS` are the set, filed under `WEBGPU_F16` and
  `WEBGPU_F16_COMBINED`. `native::Gpu` asks for `shader-f16` where the adapter has it, gains `f16_signature`,
  `f16_combined_signature` and `computes_f16`, and a device without the feature refuses every probe of the set. The
  probe page and `gpu-probe` measure it beside the `f32` set.
- The probe page deployed to a static host proposes what it found as a GitHub pull request: links to GitHub's
  new-file page, filled in with plain-text files for the registry's `submitted/` directory, which the tests check and
  `mise run gpu-probe-fold` files into the registry. A visit with two GPUs fits in one file; more are split between
  GPUs into one pull request each. `et-gpu-probe`'s new `result_names` names the values such a file gives. The
  registry is now a directory, `libs/gpu-probe/signatures`: a header and one file of entries per interface, from which
  `signatures.json` is generated as before.
- `et-gpu-probe-server` collects GPU probe signatures over HTTPS into `libs/gpu-probe/signatures`: a paste form
  at `/submit`, JSON submissions at `POST /register`, each added as a new entry or as another place a known one was
  seen. `mise -E webprobe run gpu-probe-server` serves this machine and `mise -E webprobe run gpu-probe-server-lan`
  the LAN. Its TLS and LAN-address code is the new `et-https-listener` crate, which `et-ws-server` now re-exports as
  its `tls` and `net` modules; its new `generate_tls_certs_covering` puts extra names, such as LAN addresses, in a
  self-signed pair. Beside it, `gpu-probe` probes every GPU adapter of this machine, software renderers included, and
  its CPU, and adds whatever sightings the registry is missing, driving the GPUs through `et-gpu-probe`'s new `native`
  feature. The same feature builds for `wasm32`, opening the browser's WebGPU, and every `native::Gpu` call is async.
  The server serves a probe page that runs the probe sets as WASM, through WebGL 2 and WebGPU, and submits each
  signature; `mise -E webprobe run gpu-probe-page` builds and serves it on plain HTTP at localhost, which `--http`
  allows on a loopback only. The tools and tasks that build, serve and drive the page are in the opt-in `webprobe`
  mise env.
- The probe page also puts the probes to WebGL 1, which some browsers offer while withholding WebGL 2 and WebGPU, and
  takes both WebGL interfaces in each mode the research page does: a shader a probe, filed as `webgl1-split`, and
  every probe in one shader, filed as `webgl1-combined` and `webgl2-combined`. `et-gpu-probe`'s new `batched` writes
  those shaders, in GLSL ES 3.00 or 1.00 by `Glsl`, and halves a combined shader the browser refuses until the probe
  it will not take is alone. `mise -E webprobe run gpu-probe-browser <browser>` probes Firefox or a Flatpak browser
  from a fresh profile, Mullvad Browser and Tor Browser with NoScript left out.
- A WASI module can read a lidar. `et-ws-wasi-runner`'s new `lidar` feature, on by default, hosts
  `et:ws-wasi/serial`, lending a guest the serial ports its `SERIAL_PORTS_<NAME>` variables name: a device, or
  `tcp://<host>:<port>` for one a bridge such as ser2net serves. The interface's own `serial-host` world, which the
  `module` world now includes, keeps it out of `runner`. A guest that imports it fails to instantiate on a board or on
  a runner built without the feature. The new `wasi-lidar1` module reads the COIN-D6 lidar on Hiwonder's MentorPi
  robot through the port lent as `lidar`, storing each revolution as `lidar-scan.json` in its agent's bucket. The new
  `et-lidar` crate decodes the COIN-D6's serial stream, `no_std` for a board, and encodes its packets for a simulated
  lidar.
- Three pyo3 modules read Hiwonder's MentorPi robot, each from a worker thread its `init` starts, storing the latest
  of what it reads in its agent's bucket. `pyo3-lidar1` stores the same `lidar-scan.json` as `wasi-lidar1`;
  `pyo3-imu1` reads the IMU on the robot's controller board, from the port `SERIAL_PORTS_CONTROLLER` names, as
  `imu-reading.json`; and `pyo3-media1` captures the camera that `MEDIA_CAMERA` names as `camera-frame.jpg` and the
  microphone that `MEDIA_MICROPHONE` names as `microphone-clip.wav`. The `python` mise env installs what they import
  as `pipx:pyserial`, with OpenCV and sounddevice beside it.
- `edge-toolkit`'s new `edge_toolkit.serial` opens the port a `SERIAL_PORTS_<NAME>` variable names, a device through
  pyserial (the new `serial` extra) or a TCP bridge. A pyo3 module imports it from this repository's source by naming
  `libs/python-edge-toolkit` on `PYO3_PYTHONPATH`.
- `et-ws-wasi-runner` runs Wasm 1.0 core modules beside WASI components, on NASA's SpaceWasm interpreter, with its
  new `core-modules` feature, on by default. It picks the engine from the fetched module's header, so a scenario's
  `runner: wasi` covers both. A core module reaches the hub through the `et` imports, which the new `et-core-guest`
  crate defines and wraps in a typed guest API for the `wasm32v1-none` target; `core-math1` is the first such module,
  and `verification/local/input/core-math1.yaml` pairs it with the WASI trigger. A runner built without the feature
  fails a core module with `RunnerError::CoreModulesDisabled`.
- A board runs Wasm 1.0 core modules too. `et-ws-wasi-runner`'s `board::run_core_module` hosts one's `et` imports on
  the board's `Platform` and `Transport`, its memory drawn from the same `MemoryBudget` as a component's, and
  `core_module::is_core_module` tells one from a component or a precompiled guest by its header. `board::run_guest`
  runs a guest of either kind, rerunning it after `board::RERUN_DELAY` when it fails in itself. `RUNNER_GUESTS` may
  name a core module for et-ws-server-firmware, whose build checks its imports against the `et` functions, now listed
  as `et_core_guest::abi::IMPORTS`, and builds it in as its package holds it, with nothing compiled ahead of time.
  `core-math1`'s `firmware-pico-plus2` deployment now builds.
- `et-math1` holds the math1 family's `FedAvg` kernel, input pointer and output JSON, which the Rust math1 twins and
  triggers now share rather than each carrying a copy.
- `generated/specs/rest.md` and `generated/specs/ws.md` document the REST API and the WebSocket protocol in Markdown:
  every operation, message and shared schema, with the side of the hub that sends each message. They are rendered
  from `rest.yaml` and `ws.yaml` and regenerated with them.
- `ws.yaml`'s `sendWsMessage` and `receiveWsMessage` operations list the messages each carries, and its `ws` channel
  lists all of them, so AsyncAPI tools see which side sends what.
- `edge-toolkit` builds as `no_std` + `alloc` with `default-features = false`, keeping the WebSocket protocol types
  in `ws`, `ports`, the `BasicAuth` struct and the in-memory agent registry of `ws_server`. The new default `std`
  feature restores everything else, the registry file included. `et-org` is `no_std` unconditionally.
- `et-ws-service` builds as a `no_std` + `alloc` hub with `default-features = false`: `hub::Link` routes each agent's
  frames through the registry and hands back what to send where, leaving the transport, ids and clock to the
  embedder. Its features `std` (the actix-web hub), `nats` (the backplane) and `otel` (spans and metrics) are
  separate. Without `nats`, `WsConfig` has no `backplane`.
- `et-ws-service`'s `board` feature, on by default, adds `picoserve_hub::Hub`: a `no_std` hub serving
  `GET /ws` over HTTP and WebSocket through picoserve on any socket the embedder accepts, such as an `embassy-net`
  `TcpSocket`. It is a local hub, with no backplane, admin API, idle timeout or registry file. A crate awaiting
  `Hub::serve` needs `#![recursion_limit = "256"]`.
- `picoserve_hub::Hub::local` joins an agent the embedder runs itself to the hub, with no socket between them: a
  `LocalLink` routes what it sends as a connection's frames are, queues what others send it, and disconnects the agent
  when dropped. It is how a board's own runner reaches the hub beside it. Its `send_text` and `send_binary` refuse a
  frame larger than the hub reads from a socket with `FrameTooLarge`.
- `et-modules-service` and `et-storage-service` build as `no_std` + `alloc` without their new default `std` feature,
  and each serves through picoserve under its new `board` feature. `et_modules_service::picoserve::ModuleRoutes`
  serves the modules a `Modules` builds into the binary under `/modules` and `/`, as the `std` service serves them
  from disk, redirecting a module listed as served elsewhere to a base URL. `et_storage_service::picoserve`'s
  `StorageRoutes`, mounted at its `path()`, serves agent storage at `/storage/{agent_id}/{filename}`, held to the `std`
  service's ownership rule against an `AgentRegistry` and kept in the embedder's `Storage`, each file at most
  `MAX_STORED` bytes. Both are used with `default-features = false` from the workspace, so a consumer of the `std`
  service now names the `std` feature.
- The `et-ws-server-firmware` firmware runs the hub on a Raspberry Pi Pico 2 W, an ESP32-C6 or a Pimoroni Pico
  Plus 2 W, over the board's Wi-Fi. `MISE_ENV=rust mise run build-firmware-pico2w` fetches the Pico's radio blobs and
  builds it for the Pico, `build-firmware-esp32c6` for the ESP32-C6, and `build-firmware-pico-plus2w` for the Pico Plus
  2 W, each for the network `WIFI_NETWORK` and `WIFI_PASSWORD` name, embedding the modules `MODULES_PATHS` names and
  serving `MODULES_ROOT` at `/`. The Pico Plus 2 W makes its 8 MiB of PSRAM the heap, and also runs each wasi runner
  `RUNNER_GUESTS` names beside the hub, its guest compiled into the firmware and its websocket a link into the hub.
  Every board serves agent storage from memory, and the guests' storage buckets are that same storage, so an agent on
  another machine reads what a guest wrote. Built with `HUB_ADDRESS` naming a hub elsewhere, `address:port`, the
  firmware serves nothing and runs its wasi runners against that hub instead, over the board's own sockets.
- `et-cli generate-deployment --output-type firmware-pico2` writes a `mise.firmware-pico2.toml`, `firmware-esp32c6` a
  `mise.firmware-esp32c6.toml`, and `firmware-pico-plus2` a `mise.firmware-pico-plus2.toml`, whose `firmware-flash`
  task builds that firmware with the scenario's modules in it and loads it onto a board, with picotool or espflash.
  The npm packages the modules use, such as onnxruntime-web, are redirected to jsDelivr rather than built in. The
  board's firmware decides which runners it runs: the Pico Plus 2 W runs a scenario's `wasi` runners, and every other
  runner, or a runner with `limits:`, is refused; the other boards refuse any runner. A scenario with `machines:` or
  published artifacts is refused on every board. Its `firmware-host-test` task serves the same modules from the host,
  and runs the same runners, as the firmware's host build does, and fetches every module it lists, with no board
  needed.
- A scenario's machine names the hardware it is with `device:`. A board (`pico2`, `esp32c6` or `pico-plus2`) as the
  first machine runs the hub as that board's firmware, serving every module of the scenario, with the runners its
  firmware hosts beside it, while each other machine runs its share as the format's tasks and reaches the board's hub
  at its `address`. A board on any other machine runs only the runners placed on it, built as firmware that serves
  nothing and reaches the server's hub at `HUB_ADDRESS`. The `mise.toml` gains `firmware-build-<machine>` and
  `firmware-flash-<machine>` tasks for each board, each built in a target directory of its own, a
  `firmware-host-test-<machine>` for a board running the hub, and no collector when the server is a board. Only
  `mise`, `dekit` and `process-compose` deliver such a scenario.
- `et-firmware-modules` generates the source a firmware's build script writes to build ws-modules into its image,
  from the same `MODULES_*` variables, so every board's firmware embeds modules the same way. Its `board` writes what
  the board a target picks bakes in -- the Wi-Fi network, and the Pico 2 W's radio blobs and memory layout -- and
  returns the directives that link it. Its `guests` compiles each runner's guest for the board, refusing one that
  imports what a board does not host, or guests needing more memory than the board holds for them.
- Native REST requests retry transient HTTP 408/429/500/502/503/504 responses as well as transport failures, using a
  bounded backoff policy for replayable idempotent operations. Permission errors, non-idempotent methods and streaming
  request bodies are not retried. Storage-call timings include the retry/backoff interval; retry attempts are logged.
- Recovery supervision reconnects after hub interruptions and restores incident context with explicit observation gaps.
  Optional dependency checks, fleet action limits, bounded backoff with jitter and sustained-recovery assessment extend
  the existing restart policy. Reports distinguish observed failure conditions from reasons for withholding actions.
- `edge-toolkit`'s `board` module lists the interfaces a board's runner hosts, and its `Guest` reads what a component
  imports and how much memory it starts with, so a guest can be checked against a board before it is built in.
- `et-ws-wasi-runner` builds as `no_std` + `alloc` without its new default `std` feature, and with its new `board`
  feature its `board` module runs a guest on a microcontroller: compiled ahead of time with `engine::precompile` (the
  `precompile` feature) for the board's Pulley target, and hosted through the firmware's `board::Platform` and
  `board::Transport`. The transport is the hub as the guest reaches it, its storage included: a board running the hub
  answers from `board::Buckets`, and `board::net::NetTransport` reaches a hub on another machine over the board's own
  sockets, its websocket framed by `edge-ws` and its storage over HTTP, while a task of the board's runs
  `board::net::drive`; `board::net_tokio` gives it tokio's sockets on a host. Every guest draws its memories and
  tables from one `board::MemoryBudget`, which refuses growth past what the board holds for them.
- An opt-in `et-recovery-supervisor` service observes application progress and coordinates bounded Kubernetes recovery.
- The Python SDK provides recovery lifecycle messages and integrity-checked checkpoint storage helpers.
- A scenario can list `machines:` to span several hosts. The first is the server, running the hub and the collector,
  and each agent runs on the machine that lists it. k3s pins each `Deployment` with a node selector on
  `edge-toolkit/machine`, compose gives each machine a profile, mise adds a `machine-<name>` task per machine, and
  dekit tags each task with its machine. A runner off the server reaches the hub at the server's `address`. A
  scenario without `machines:` renders as before.
- A scenario can set resource limits per process: `limits:` on an agent, and `limits:` on `services.hub` and
  `services.collector`, a new top-level table of settings for the hub and the collector. The fields are every
  resource control compose enforces on cgroup v2 without naming a host device. Compose and k3s both apply each one
  to the same cgroup value. k3s does so for the fields the Pod API lacks through the upstream `ulimit-adjuster` and
  `nri-memory-qos` NRI plugins, refusing a limited pod on a node without them. Every compose service now runs
  under the CPU and memory defaults the k3s manifests have always set.
- A scenario can publish ports outside a k3s cluster with `expose:`: `services.hub.expose` lists the hub's `ws`
  and `wss`, so a browser can open a k3s deployment's hub, and an agent with a web or pyo3 runner lists the ports
  its module listens on. Each becomes a `LoadBalancer` `Service` that k3s's ServiceLB binds on the machine running
  the process, and the README lists their addresses. A scenario is now rejected, in every format, when two
  processes on one machine would use the same port, including an agent port that is the hub's or the collector's.
- A new output type, `process-compose`, writes a `process-compose.yaml` that runs the `mise.toml` tasks under
  process-compose, each waiting on what it talks to being ready, as `dekit.yaml` does.
- An agent with a runner can set `schedule:` -- a five-field `cron` expression and an optional IANA `time_zone` -- to
  run as a job, started on each tick and skipped while the previous run is still going. k3s renders it as a
  `CronJob`, compose adds an Ofelia `scheduler` service that restarts the runner's container on each tick, and
  process-compose schedules the task itself. Generating mise or dekit for a scheduled scenario is an error.
- `et-actix-web-config` 0.1.0: actix-web's `HttpServer` settings as a serde struct, for reading them from environment
  variables. Each unset setting keeps actix's own default, and a value actix would panic on is rejected while it is
  read. It depends on no other crate of this project, so it can be used on its own.
- `et-ws-server` reads its `HttpServer` settings from `HTTP_*` variables, such as `HTTP_WORKERS`,
  `HTTP_KEEP_ALIVE` and `HTTP_SHUTDOWN_TIMEOUT`.
- Hubs scale out. `WS_BACKPLANE=nats://<host>:<port>` points several `et-ws-server` instances at one NATS server
  with JetStream, and they then share one agent directory, one mailbox of unacknowledged direct messages and
  delivery between them. An agent on any hub lists, messages, broadcasts to and acknowledges agents on every other,
  uploads to storage through any hub, and can reconnect to a different hub without losing what was queued for it.
  The default, `local`, behaves as before. In NATS mode the `WS_AGENT_REGISTRY` file is neither read nor written. The
  new `et-hub-backplane` crate holds the NATS side.
- A scenario can run a hub on more than one machine: `services.hub.machines` lists them, the server among them. Each
  runner joins the hub on its own machine, or the server's when its machine runs none. Every format then also runs a
  NATS server and a rustfs object store on the server, which the hubs share as their backplane and their agent
  storage, so an upload through one hub reads back through any other. `services.backplane` and `services.storage`
  take `limits:` for the two. `secrets.env` carries the store's secret as `AWS_SECRET_ACCESS_KEY` and
  `RUSTFS_SECRET_KEY`. A scenario without `services.hub.machines` renders as before.
- `WS_MESSAGE_RETENTION=all` makes the hub keep every unacknowledged direct message a recipient has from a sender,
  rather than only the newest. The default, `latest-per-sender`, behaves as before.
- An operator can block an IP address, or evict a misbehaving agent. `PUT /blocked-ips/{ip}` blocks an address: the
  hub closes every socket from it within a second, refuses its WebSocket upgrades, and refuses its `/storage`
  requests with 403. `DELETE /agents/{agent_id}` blocks the address the agent last connected from the same way, and
  drops the direct messages it sent that no recipient has acknowledged yet. With a NATS backplane a block reaches
  every hub through the new `et-blocked` KV bucket, including hubs that join later. A local hub saves it in
  `registry.yaml`. Both routes need `WS_ADMIN_TOKEN` set on the hub and presented as an `Authorization: Bearer`
  token. While the variable is unset, the admin API answers 403. `et-cli block-ip --hub-url <url> --ip <address>` and
  `et-cli evict-agent --hub-url <url> --agent-id <id>` send the requests, reading the token from `WS_ADMIN_TOKEN`.
  There is no unblock yet; remove the address from `registry.yaml` or the KV bucket and restart the hubs.

### Changed

- **Breaking:** the storage routes answer `400` for an agent id that `edge_toolkit::ws_server::is_valid_agent_id`
  refuses, as `StorageError::InvalidAgentId`, and for a filename that is not an `et_path::Filename`: an empty or
  non-ASCII name, one with a space or anything else a shell would read, or one Windows reserves, such as `con`.
  A client storing such a file renames it. Both names are percent-decoded once before they are checked, so
  `model%2Bcpu.json` is stored as `model+cpu.json` rather than under its encoded spelling, and a `%2F` is refused.
  `et_sanitise::is_plain_name` now refuses an empty name, and a `]`, too.
  `et_storage_service::routes::validate_names` returns the `Filename`, which `object_path` now takes, and
  `StorageError::InvalidFilename` carries the `et_path::FilenameError`. The REST spec types the storage routes'
  `filename` as a `Filename` schema, so `et-rest-client`'s `get_file`, `put_file` and `head_file` take a
  `&types::Filename`; parse one from a `&str` with `str::parse`. The Dart client gains a `Filename` model.
- **Breaking:** `et_sanitise::is_quotable_path` refuses a path holding a name with a `\` or a `/`: a `\` in a name on
  Unix, or a `/` in a name of a Windows `\\?\` path. `et-cli` therefore refuses a scenario whose `module_paths:`
  resolve under such a directory; rename it.
- **Breaking:** the OpenTelemetry crates are on 0.33 (`opentelemetry`, `opentelemetry_sdk`, `opentelemetry-otlp` and
  the rest of the family) and `tracing-opentelemetry` on 0.34. `et-otlp`'s `OtelHandles` providers are now the 0.33
  types, so a consumer that touches them moves its own OpenTelemetry dependencies to 0.33.
- **Breaking:** `et-hub-backplane` is on `async-nats` 0.53. The `source` of `BackplaneError::Connect` and
  `BackplaneError::Nats` is now the 0.53 `async_nats::ConnectError` and `async_nats::Error`, so a consumer that
  inspects either through its own `async-nats` dependency moves it to 0.53. Over TLS, a hub now verifies a cluster
  node it learns of by IP address against the name `WS_BACKPLANE` reached its seed by, not against that node's own
  address, so a `tls://` cluster whose node certificates carry only their own IP addresses no longer fails over to
  the other nodes: the handshake to each is refused. Name the seed by a host name in `WS_BACKPLANE`, and put that
  name in every node's certificate.
- **Breaking:** `et-ws-wasi-runner`'s `HostState::wgpu_instance` is a `OnceLock<Arc<wgpu_core::global::Global>>`,
  created on the first `wasi:webgpu` use rather than with the store, so a guest that never touches WebGPU never
  initialises a GPU backend. Code that read the field as an `Arc` reads `wgpu_instance.get()`, which is `None` until
  a guest has used WebGPU.
- `et-ws-wasi-math1-sender` waits for another agent to be connected to the hub before it opens its broadcast window,
  polling the roster for up to four minutes and broadcasting anyway if none arrives. A twin is started only once the
  trigger has registered, so broadcasting immediately spent the window on the twin's startup -- 48s on a GitHub
  runner, 102s on a cold workstation -- rather than on the exchange. How many pointers go out is now
  `et_math1::BROADCASTS`, shared with the browser `math1-sender` so the two cannot drift.
- **Breaking:** a millisecond delay is unsigned across `et-web`: `sleep_ms` and `sleep_ms_on` take `u32`, and the new
  `set_interval_ms` and `set_timeout_ms` do too, returning the `i32` handle `clearInterval` and `clearTimeout` take.
  `WebIDL` types a timer's delay as a `long`, so every web-sys binding takes `i32` and a caller could ask to wait a
  negative time, which the browser silently clamps to zero. A delay past what a browser accepts -- beyond 24.8 days --
  is now refused with `TIMER_DELAY_TOO_LONG` rather than truncated. `et-ws-nfc`'s `scanOnceWithTimeout` export takes
  an unsigned timeout for the same reason, and `et-ws-wasm-agent` no longer clamps an out-of-range alive interval to
  `i32::MAX`.
- **Breaking:** a GPU probe registry row's `browser_version` may be a range, its first and last release joined by
  `to`, as `157.0.8103.80 to 158.0.8127.44`, which takes in every major version between. A reader of
  `signatures.json` or the curated YAML that compares `browser_version` as one release must read a range.
- **Breaking:** `et_ws_web_runner::run_module` takes the query its module sees as `location.search`, which
  `et-ws-web-runner` reads from `LOCATION_SEARCH`; pass `""` for none. `et-ws-graphics-info` reads `memory-fill=<MiB>`
  from it (0 for no bound, `dirty` for non-compressible data) and stores how the fill ended, in the device's words, as
  `gpu-memory-fill.json`.
- **Breaking:** `et-ws-pyo3-runner` no longer exits when it loses its hub. It rejoins under the agent id it held, so it
  keeps its storage bucket and receives the direct messages queued for it, and the module's `on_connect` runs again.
  `WS_RECONNECT_TIMEOUT` bounds how long it keeps trying before exiting with an error, which is until the hub is back
  when unset; `0s` restores stopping with the connection. Frames the module sends while it is offline wait in memory and
  go out in order once it has rejoined. A hub refusing its address as it rejoins, as one does after an eviction, stops
  it cleanly. `et-ws-runner-common`'s `connect_and_register` no longer retries an upgrade the hub answers
  `403 Forbidden`, returning the new `ConnectError::Refused` at once, and `et-recovery-supervisor` ends supervision on
  it instead of retrying.
- **Breaking:** every runner, not only `et-ws-pyo3-runner`, reads `WS_AGENT_ID` and `WS_RECONNECT_TIMEOUT`, and
  `PYO3_AGENT_ID` is gone: set `WS_AGENT_ID` instead, which `et-cli` now generates for a recovery workload.
  `et-ws-wasi-runner` and `et-ws-web-runner` rejoin a lost hub under the id they held, as the pyo3 runner does. A wasi
  guest sees its websocket `connecting` meanwhile, its `send` waits for the new connection, and `recv` hands it the
  new `et-connect-ack`; it is `closed` once the rejoin gives up. A web module's own `WebSocket` to the hub stays open
  through the outage, holding what it sends, and receives the new `et-connect-ack`; it sees the close only when the
  rejoin gives up, and, unable to see the `403`, an evicted one keeps trying until `WS_RECONNECT_TIMEOUT`. Anything
  that stops the hub to end a wasi or web runner must set `WS_RECONNECT_TIMEOUT=0s` or `RUNNER_TIMEOUT`.
  `et-ws-runner-common` gains `join`, which picks the id and the time to wait for a first join or a rejoin, and moves
  the settings into `WsConfig`; `et-ws-pyo3-runner`'s `AgentConfig` is replaced by it, and the wasi and web runners'
  `run_module` and `HostState::new` take it in place of the URL and ack timeout.
- **Breaking:** duration settings are read by jiff rather than the unmaintained humantime: `RUNNER_TIMEOUT`,
  `WS_CONNECT_ACK_TIMEOUT`, `WS_CONNECTION_TIMEOUT` and the `HTTP_*` timeouts and keep-alive. `15s`, `500ms` and
  `1m30s` read as before, and an ISO 8601 duration such as `PT15S` is now accepted too. Days, weeks, months and years
  are refused, as is a bare number with no unit such as `0` (write `0s`), and units must run from largest to smallest,
  once each. In `edge-toolkit`, `config::deserialize_optional_humantime` is renamed `deserialize_optional_duration`,
  and in `et-actix-web-config`, `KeepAliveSetting`'s `TryFrom<String>` error is now `jiff::Error`.
- **Breaking:** `gpu-probe-server` listens on port 8444 by default, its own entry in `edge_toolkit::ports::Services`
  (`GpuProbeServer`), rather than 8443, the hub's secure WebSocket port. Pass `--port 8443` to keep the old port.
- **Breaking:** a GPU probe registry row may give `browser`, `os`, `cpu_arch`, `gpu`, `backend` and `window` a value
  outside the set the registry names, which is kept as its text rather than refused, so `et-gpu-probe-server`,
  `gpu-probe` and the probe page record a device, browser or system the registry has no name for yet; the server
  writes such a value quoted. In `et-gpu-probe`, `Browser`, `GpuVendor`, `Backend` and `Window` each gain an
  `Other(String)` and are no longer `Copy`, nor is `Sighting`, whose `system` and `cpu_arch` are now the new
  `Named<OS>` and `Named<Architecture>`; their `FromStr` cannot fail, `GpuVendor::name` borrows, and the new
  `Sighting::others` names the fields given such a value. A row giving one of those fields as empty text is refused as
  missing it, and a row carrying a field the registry does not know is still refused.
- **Breaking:** every published crate now declares a minimum supported Rust version of 1.100, which cargo enforces;
  build with Rust 1.100 or newer. Before, only `et-ws-web-runner` declared one, at 1.99.
- **Breaking:** `edge-toolkit` built without `std` holds the agent registry, `ws_server`, only with its new `board`
  feature, which brings in the spin lock it is kept under; `board` also adds `board::BoardLock`, that lock, for the
  rest of a board's shared state. Likewise `et-ws-service` without `std` holds its `hub` routing core only with
  `board`, which now turns on edge-toolkit's, and `et-storage-service`'s `board` does the same for its routes. A
  `no_std` user of any of them adds `board`; with `std` the registry keeps `std::sync::Mutex` and nothing changes.
- A board hosts `wasi:clocks/wall-clock`, which every guest built with Rust 1.100 imports for its standard library's
  locks. A board keeps no calendar, so the time it gives is how long its clock has run. The interface moves from
  `edge_toolkit::board::COVERAGE_IMPORTS` to `HOSTED_IMPORTS`.
- **Breaking:** `et-ws-wasi-runner` built with `nn` no longer links ONNX Runtime: it opens the library when a guest
  first uses `wasi:nn`. Set `ORT_DYLIB_PATH` to the library to use, as the runner's image now does, or keep one
  beside the runner. Without either it asks the system for one by name, and on Windows that is the older copy in
  System32, which the runner refuses by version.
- **Breaking:** `et_ws_wasi_runner::run_module` takes the serial ports it lends a component as a fifth argument, a
  `BTreeMap` from each port's name to its device. Pass an empty map to lend none, as a build without the `lidar`
  feature does whatever it is given.
- **Breaking:** The modules moved from `services/ws-modules/` to `modules/<type>/`, the type being the runtime that
  loads them: `web`, `wasi`, `core` or `pyo3`, as `edge_toolkit::config::MODULE_TYPE_DIRS` lists them.
  `default_modules_folders` returns those four in place of `services/ws-modules`, and a generated deployment stages
  each module at `/app/modules/<type>/<name>`. A hub configured with the old path, or a deployment generated before
  this change, must be pointed at the new one or regenerated. The Zig modules' shared build moved to
  `libs/zig-shared`.
- **Breaking:** The pyo3 modules' directories no longer repeat the `pyo3-` of their parent: `modules/pyo3/math1`,
  `modules/pyo3/lidar1` and the rest, in place of `modules/pyo3/pyo3-math1`. A scenario names them as before, as
  `type: "pyo3-math1"`, because `et-cli` now keys a module under `modules/<type>/` by its package name less
  `@edge-toolkit/et-ws-` rather than by its directory, which for every other module is the same name. A deployment
  generated before this change stages them at the old paths and must be regenerated, and a `PYO3_PYTHONPATH` naming an
  old directory must name the new one.
- **Breaking:** `et_ws_server::routes::HealthResponse`, the answer to `GET /health`, is now
  `et_ws_service::health::HealthResponse`, since a board's hub gives the same answer; import it from there.
- **Breaking:** `et-ws-wasi-runner`'s host runner, its binary and `run_module` are behind the new default `std`
  feature, which `nn`, `webgpu` and `coverage` imply. A build with `default-features = false` and none of them now
  gets the `no_std` board runner and no binary; add `std` to keep the host runner. `server_message_to_wit` moved from
  `host::ws` to `convert`, and `Bucket` from `host::wasi_keyvalue` and `kv_not_implemented` from `host` to
  `keyvalue`.
- **Breaking:** `et-cli` refuses a scenario whose `module_paths:` entry, or a module directory found under one, has a
  name a shell would need quoted or that some filesystem could not hold, such as `my mod`, `mod$(id)` or `con`; rename
  the directory. Generated deployments no longer escape these paths. The check is the new `et-sanitise` crate, which
  accepts a name only when both sanitize-filename, with its Windows rules, and shlex leave it unchanged.
- **Breaking:** Recovery state is bound to its complete configuration. Changing configuration requires a new state
  location or an explicitly provisioned new job. Legacy reports retain their restart budget and are archived in the
  new context.
- The workspace requires actix-web 4.17.
- **Breaking:** the minimum supported Rust version is 1.99.0, up from 1.91.1, for every published crate.
- **Breaking:** an agent's IP address is always known. `AgentSummary::last_known_ip` and
  `AgentRecord::last_known_ip` are `IpAddr` rather than `Option<String>`, and `AgentRegistry::connect_agent` takes
  an `IpAddr`. On the wire, `last_known_ip` in an `et-list-agents-response` is a required IP string, never null,
  and the generated Dart and WIT bindings follow suit. A `registry.yaml` holding a null or non-IP
  `last_known_ip` no longer loads.
- **Breaking:** the hub takes a client's IP from the socket peer only, ignoring `Forwarded` and `X-Forwarded-For`,
  so behind a reverse proxy every agent reports the proxy's address. A request with no peer address, such as one
  over a Unix domain socket, is refused, and `et-ws-server` listens on TCP only.
- **Breaking:** `et-ws-server` takes no command-line arguments. Its one flag, `-a` / `--agent-registry`, is now the
  `WS_AGENT_REGISTRY` environment variable, still defaulting to `registry.yaml`, and `et_ws_server::cli` is gone.
  Generated k3s manifests set the variable instead of overriding the container's `command` and `args`.
- **Breaking:** `PUT /storage/{agent_id}/{filename}` accepts a write only while the agent is connected, and only
  from the address it is connected from; anything else is answered `403`. An upload made on an agent's behalf must
  now come from the agent's own host while it is connected.
- **Breaking:** `AgentRegistry::queue_direct` and `NatsBackplane::queue` take a `MessageRetention`.
  `Backplane::knows` is replaced by `Backplane::presence`, and `Presence::Connected` carries the agent's
  `last_known_ip`.
- **Breaking:** `registry.yaml` is now a map with `agents` (the former top-level map of agent records) and
  `blocked_ips`. A file in the old layout still loads, and is written back in the new one. The `/storage` `GET`
  and `HEAD` handlers, like `PUT`, now take the agent registry and are generic over its session type, so an app
  serving them must register an `AgentRegistry`.

### Fixed

- A firmware deployment writes each module directory into its `MODULES_PATHS` escaped for the double quotes, so a
  scenario on a Windows share embeds `\\server\share\...` rather than the `\server\share\...` its shell used to read.
- `et_path::relative_path_from` gives the target whole when it is on another root than the directory, another Windows
  drive or a share, rather than a relative path that named it under the directory's root. A deployment generated on
  one drive from a scenario on another, or on a share, now names the scenario's modules where they are.
- **Breaking:** an `et-connect` naming another agent id on a connection that already holds one is answered with
  `et-invalid`, and the connection keeps its id. The hub used to take the second id while the first kept the
  connection's session, so messages for the first agent reached the second, and closing the connection left the
  first connected. An `et-connect` naming no id on such a connection is answered with the id it holds rather than a
  fresh one. An agent that needs another id opens a connection for it. `hub::Link::connectable` gives the refusal.
- A connection that closes after another on the same hub took its agent over no longer marks that agent disconnected
  in the backplane's directory when the agent has reclaimed it meanwhile, so direct messages for it are delivered
  rather than queued. Nor does a connection displaced while its announcement is in flight write it afterwards, which
  left the directory listing the agent as connected after its new connection closed, or replaced the entry of the hub
  the agent had moved to. `et-hub-backplane` gains `NatsBackplane::withdraw_unless`, which leaves the agent connected
  while the hub says one of its connections still holds it, and `NatsBackplane::announce_if`, which writes only while
  the hub says the announcing connection still holds it.

## [0.3.0] - 2026-10-15

### Changed

- `et-client-event` carries a CloudEvents 1.0 envelope under `event`, with `type` `et.<capability>.<action>`,
  `source` the producing module's served path, and `data` the former `details`. The flat `capability`, `action` and
  `details` fields are gone, so senders and hubs from before this change cannot exchange client events (#140,
  #141).
- The envelope's `time` is a typed timestamp: `CloudEvent::new` takes a `DateTime<Utc>`, and the schema declares
  `format: date-time`.
- The envelope's `specversion` is the `SpecVersion` enum. WIT carries it as a `spec-version` string alias, Dart as
  `SpecVersion.v1_0`, Python as `SpecVersion.field_1_0`.
- An event whose `time` is not an RFC 3339 timestamp, or whose `specversion` is not `1.0`, fails to decode, and
  the hub drops it with a logged warning and no reply, as it does any malformed frame.
- `et-ws-wasm-agent` 0.3.0: `send_client_event` takes the module's `source` as its first argument, which
  `et_org::served_npm_module_path!()` supplies.
- The WebSocket protocol is version 0.2.0, in the AsyncAPI spec and in the `et:ws-messages` and `et:ws-wasi` WIT
  packages. A WASI module built against 0.1.0 no longer instantiates in `et-ws-wasi-runner`; rebuild it.
- `et-ws-wasi-runner` runs on wasmtime 49, through `wasi-webgpu-wasmtime` 0.4.
- Every published crate takes a minor version bump for the protocol change: `edge-toolkit` 0.4.0, `et-ws-server`
  0.3.0, and the rest to their next minor version.

### Added

- `edge_toolkit.events.client_event` builds the envelope for Python modules.
- The `edge-toolkit` Python package and the `et-ws` package it depends on are published to PyPI, through the
  `publish-python-packages` maintainer task.

## [0.2.1] - 2026-10-01

### Added

- Scenario inputs can name external modules for mise deployments; Docker Compose and k3s deployments include them
  and their build contexts, and an unsupported deployment type reports a clear error (#135).
- A valid, safe agent id can be assigned directly; an invalid one falls back to a generated id (#135).
- Published deployments configure persistent agent storage (#135).
- README badges for the test workflow, coverage and the crate listing (#134).

### Changed

- Version bumps for the storage and WebSocket service crates (#136).

## [0.2.0] - 2026-09-24

### Added

- Runner deployments: generated deployments launch headless web, WASI and Python runners and wait for hub
  readiness, with a container image for each runner (#125, #127).
- WASI math1 sender and twin modules, with WASI and pyo3-math1 verification scenarios (#127).
- k3s deployment output for verification scenarios, with hardened non-root runtime configuration and stored-model
  verification for math1 (#128).
- `et-cli npm-module-path`, and scenario-specific module images for Docker deployments (#124).
- Deployment generation from released artifacts as well as local builds, across mise, Docker Compose and k3s, with
  multi-architecture service images (#131).
- Modules published to GitHub's npm registry and consumed from there (#132, #133).
- Minimal CI for tier 3 platforms (#129).
- Duplicate-code checking, with connection timeouts and shared helpers for the browser WebSocket workflows (#121).

### Changed

- Scenario deployments generate reproducible, policy-compliant credentials (#124).
- Linux package prerequisites come from mise bootstrap packages (#122); mise bumped to 2026.9.0 (#123).
- Dependency bumps and higher test coverage (#130).

## [0.1.0] - 2026-09-02

### Added

- First release: the WebSocket hub (`ws-server`) with its agent registry, per-agent storage and module serving; the
  browser WASM agent; and node module packages in Rust, JavaScript, Dart, Kotlin, Python, C#, Java, R and Zig, plus
  WASI and native-Python runners.
