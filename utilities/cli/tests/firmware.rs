//! Covers the firmware formats, mostly through `firmware-pico2`: which modules a firmware build embeds and which it
//! redirects, the scenarios a board refuses, what `firmware-esp32c6` builds and loads differently, and the wasi runners
//! `firmware-pico-plus2` starts beside its hub. Also a board named as the server machine's `device:`, its hub reached
//! by the runners on the other machines.
#![cfg(test)]

use std::path::PathBuf;

use et_cli::{OutputType, generate_deployment, regenerate_verification};
use et_sanitise::escape_in_double_quotes;
use fs_err as fs;
use pretty_assertions::assert_eq;
use tempfile::{TempDir, tempdir};

/// A browser agent running math1, which the page loads from the board.
const BROWSER: &str = r#"cluster_name: "board"
agents:
  - name: "math1-twin"
    resources:
      - type: "math1"
"#;

/// Two wasi runners, the math1 sender and the twin it feeds, which a board with the memory runs beside its hub.
const WASI: &str = r#"cluster_name: "board"
agents:
  - name: "math1-trigger"
    runner: "wasi"
    resources:
      - type: "wasi-math1-sender"
  - name: "wasi-math1-twin"
    runner: "wasi"
    resources:
      - type: "wasi-math1"
"#;

/// The pyo3 exchange with its wasi trigger on a Pico Plus 2 W serving the hub, and the twin on a machine with mise.
const MIXED: &str = r#"cluster_name: "mixed"
agents:
  - name: "math1-trigger"
    runner: "wasi"
    resources:
      - type: "wasi-math1-sender"
  - name: "pyo3-math1-twin"
    runner: "pyo3"
    resources:
      - type: "pyo3-math1"
machines:
  - name: "hub-board"
    address: "et-hub-board.local"
    device: "pico-plus2"
    agents: ["math1-trigger"]
  - name: "edge"
    address: "10.0.0.2"
    agents: ["pyo3-math1-twin"]
"#;

/// The file `firmware-pico2` writes.
const CONFIG_FILE: &str = "mise.firmware-pico2.toml";

/// The generated firmware config, parsed.
#[derive(Debug, serde::Deserialize)]
struct FirmwareConfig {
    tasks: Tasks,
}

#[derive(Debug, serde::Deserialize)]
struct Tasks {
    #[serde(rename = "firmware-build")]
    build: Task,
    #[serde(rename = "firmware-flash")]
    flash: Task,
    #[serde(rename = "firmware-host-test")]
    host_test: Task,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Task {
    depends: Vec<String>,
    dir: String,
    env: std::collections::BTreeMap<String, String>,
    run: String,
}

/// What generating `input` in `test_root` as `format` returns, the error's text or empty, and its directory.
fn generate_in(test_root: TempDir, input: &str, format: OutputType) -> (TempDir, PathBuf, String) {
    let input_file = test_root.path().join("board.yaml");
    fs::write(&input_file, input).unwrap();
    let output_dir = test_root.path().join("output");
    let outcome = generate_deployment(&input_file, &output_dir, Some(format))
        .map_or_else(|error| error.to_string(), |_summary| String::default());
    (test_root, output_dir, outcome)
}

/// The `firmware-pico2` deployment `input` generates, which has to succeed.
fn generated(input: &str) -> (TempDir, FirmwareConfig, String) {
    generated_in(tempdir().unwrap(), input, OutputType::FirmwarePico2)
}

/// The deployment `input`, written to a scenario in `test_root`, generates as `format`, which has to succeed.
fn generated_in(test_root: TempDir, input: &str, format: OutputType) -> (TempDir, FirmwareConfig, String) {
    let (test_root, output_dir, outcome) = generate_in(test_root, input, format);
    assert_eq!(outcome, "");
    let config = fs::read_to_string(output_dir.join(format.output_file_name())).unwrap();
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();
    (test_root, toml::from_str(&config).unwrap(), readme)
}

#[test]
fn it_embeds_the_repository_modules_and_redirects_the_npm_packages() {
    let (_root, config, readme) = generated(BROWSER);
    let build = &config.tasks.build;
    for module in [
        "modules/web/math1",
        "services/ws-server/static",
        "services/ws-wasm-agent",
    ] {
        assert!(build.run.contains(&format!("$PWD/{module}")));
    }
    assert!(!build.run.contains("onnxruntime-web"));
    assert!(build.run.contains("mise -E rust run build-firmware-pico2w"));
    assert_eq!(build.env["MODULES_ROOT"], "@edge-toolkit/et-ws-server-static");
    assert_eq!(build.env["MODULES_ELSEWHERE"], "onnxruntime-web, stats-gl");
    assert_eq!(build.env["MODULES_ELSEWHERE_URL"], "https://cdn.jsdelivr.net/npm");
    assert_eq!(build.env["RUNNER_GUESTS"], "");

    assert_eq!(config.tasks.flash.depends, ["firmware-build"]);
    assert_eq!(config.tasks.flash.dir, build.dir);
    assert!(config.tasks.flash.run.starts_with("picotool load"));
    assert!(readme.contains("## Run As Raspberry Pi Pico 2 W Firmware"));
    assert!(readme.contains("MISE_ENV=firmware-pico2 mise run firmware-flash"));
}

#[test]
fn an_esp32c6_is_built_from_the_same_package_and_loaded_with_espflash() {
    let (_root, pico, _readme) = generated(BROWSER);
    let (_root, esp, readme) = generated_in(tempdir().unwrap(), BROWSER, OutputType::FirmwareEsp32c6);
    assert_eq!(esp.tasks.build.env, pico.tasks.build.env);
    assert!(esp.tasks.build.run.contains("mise -E rust run build-firmware-esp32c6"));
    assert_eq!(esp.tasks.host_test.run, pico.tasks.host_test.run);
    let image = "target/riscv32imac-unknown-none-elf/release/et-ws-server-firmware";
    assert_eq!(
        esp.tasks.flash.run,
        format!("espflash flash --monitor --log-format defmt {image}"),
    );
    assert!(readme.contains("## Run As ESP32-C6 Firmware"));
    assert!(readme.contains("MISE_ENV=firmware-esp32c6 mise run firmware-flash"));
}

#[test]
fn its_host_test_serves_the_modules_the_build_embeds() {
    let (_root, config, readme) = generated(BROWSER);
    let (build, host_test) = (&config.tasks.build, &config.tasks.host_test);
    assert_eq!(host_test.env, build.env);
    assert_eq!(host_test.dir, build.dir);
    let (paths, _) = build.run.split_once("mise -E rust").unwrap();
    let (host_paths, command) = host_test.run.split_once("mise run").unwrap();
    assert_eq!(host_paths, paths);
    assert_eq!(command, " cargo-test-pkg et-int-ws-server-firmware\n");
    assert!(readme.contains("MISE_ENV=firmware-pico2 mise run firmware-host-test"));
}

#[test]
fn it_embeds_a_module_the_scenario_keeps_beside_it() {
    let test_root = tempdir().unwrap();
    let module_dir = test_root.path().join("mine");
    fs::create_dir_all(&module_dir).unwrap();
    fs::write(
        module_dir.join("package.json"),
        r#"{"name": "mine", "main": "mine.js"}"#,
    )
    .unwrap();
    // Named relative to the scenario, as `module_paths:` is meant to be; the temporary directory holding both, which on
    // Windows runs through `RUNNER~1`, is not the scenario author's to name.
    let input = format!("{BROWSER}module_paths: [\"mine\"]\n").replace(r#"type: "math1""#, r#"type: "mine""#);

    let module_path = module_dir.display().to_string();
    let (_root, config, _readme) = generated_in(test_root, &input, OutputType::FirmwarePico2);
    // Escaped for the double quotes it is written in, which on Windows doubles each `\`.
    assert!(config.tasks.build.run.contains(&escape_in_double_quotes(&module_path)));
}

#[test]
fn it_refuses_what_the_board_cannot_run() {
    let runner = BROWSER.replace("    resources:", "    runner: \"web\"\n    resources:");
    let machines = format!("{BROWSER}machines:\n  - name: \"server\"\n    address: \"10.0.0.1\"\n");
    let published = format!("{BROWSER}artifact_source: \"published\"\n");
    for (input, reason) in [
        (&runner, "starts a runner"),
        (&WASI.to_owned(), "starts a runner"),
        (&machines, "spans several machines"),
        (&published, "uses published artifacts"),
    ] {
        let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), input, OutputType::FirmwarePico2);
        assert!(outcome.starts_with("The Raspberry Pi Pico 2 W firmware cannot deploy a scenario that"));
        assert!(outcome.contains(reason));
        assert!(!output_dir.join(CONFIG_FILE).exists());
    }
}

#[test]
fn a_pico_plus_2_w_starts_each_wasi_runner_beside_its_hub() {
    let (_root, config, readme) = generated_in(tempdir().unwrap(), WASI, OutputType::FirmwarePicoPlus2);
    let build = &config.tasks.build;
    assert_eq!(
        build.env["RUNNER_GUESTS"],
        "math1-trigger=@edge-toolkit/et-ws-wasi-math1-sender, wasi-math1-twin=@edge-toolkit/et-ws-wasi-math1",
    );
    for module in ["modules/wasi/wasi-math1", "modules/wasi/wasi-math1-sender"] {
        assert!(build.run.contains(&format!("$PWD/{module}")));
    }
    assert!(build.run.contains("mise -E rust run build-firmware-pico-plus2w"));
    assert_eq!(config.tasks.host_test.env, build.env);
    assert!(config.tasks.flash.run.starts_with("picotool load"));
    assert!(readme.contains("## Run As Pimoroni Pico Plus 2 W Firmware"));
    assert!(readme.contains("The board runs the hub, and beside it each wasi runner the scenario places on it"));
    assert!(readme.contains("MISE_ENV=firmware-pico-plus2 mise run firmware-flash"));
}

#[test]
fn a_pico_plus_2_w_refuses_a_runner_its_firmware_does_not_host() {
    let web = WASI.replacen(r#"runner: "wasi""#, r#"runner: "web""#, 1);
    let limited = WASI.replacen(
        "    resources:",
        "    limits:\n      memory: \"64m\"\n    resources:",
        1,
    );
    let published = format!("{WASI}artifact_source: \"published\"\n");
    for (input, refusal) in [
        (
            web,
            r#"Agent "math1-trigger" names the "web" runner, but the Pimoroni Pico Plus 2 W firmware runs only wasi"#,
        ),
        (
            limited,
            "The Pimoroni Pico Plus 2 W firmware cannot deploy a scenario that sets limits on a runner",
        ),
        (
            published,
            "The Pimoroni Pico Plus 2 W firmware cannot deploy a scenario that uses published artifacts",
        ),
    ] {
        let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), &input, OutputType::FirmwarePicoPlus2);
        assert!(outcome.starts_with(refusal));
        assert!(
            !output_dir
                .join(OutputType::FirmwarePicoPlus2.output_file_name())
                .exists()
        );
    }
}

#[test]
fn verification_renders_it_only_for_a_scenario_the_board_can_run() {
    let test_root = tempdir().unwrap();
    let verification_root = test_root.path().join("verification");
    let input_dir = verification_root.join("local/input");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("browser.yaml"), BROWSER).unwrap();
    let headless = BROWSER.replace("    resources:", "    runner: \"web\"\n    resources:");
    fs::write(input_dir.join("headless.yaml"), headless).unwrap();

    fs::write(input_dir.join("wasi.yaml"), WASI).unwrap();
    fs::write(input_dir.join("mixed.yaml"), MIXED).unwrap();

    let _regenerated = regenerate_verification(&verification_root, None).unwrap();
    let output = verification_root.join("local/output");
    let esp_file = OutputType::FirmwareEsp32c6.output_file_name();
    let plus_file = OutputType::FirmwarePicoPlus2.output_file_name();
    assert!(output.join("browser").join(CONFIG_FILE).is_file());
    assert!(output.join("browser").join(esp_file).is_file());
    assert!(output.join("browser").join(plus_file).is_file());
    assert!(output.join("browser/mise.toml").is_file());
    for unsupported in [CONFIG_FILE, esp_file, plus_file] {
        assert!(!output.join("headless").join(unsupported).exists());
    }
    assert!(output.join("headless/mise.toml").is_file());
    assert!(!output.join("wasi").join(CONFIG_FILE).exists());
    assert!(!output.join("wasi").join(esp_file).exists());
    assert!(output.join("wasi").join(plus_file).is_file());
    // A scenario naming a board as a machine's device, only in the formats that deliver one.
    for format in OutputType::ALL {
        let delivered = matches!(
            format,
            OutputType::Mise | OutputType::Dekit | OutputType::ProcessCompose,
        );
        assert_eq!(
            output.join("mixed").join(format.output_file_name()).is_file(),
            delivered,
        );
    }
}

#[test]
fn a_board_as_the_server_runs_the_hub_and_its_guests_as_firmware() {
    let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), MIXED, OutputType::Mise);
    assert_eq!(outcome, "");
    let config: toml::Table = toml::from_str(&fs::read_to_string(output_dir.join("mise.toml")).unwrap()).unwrap();
    let tasks = config["tasks"].as_table().unwrap();
    // No collector, no hub of its own and no guest as a task: the board runs those.
    assert_eq!(
        tasks.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "firmware-build-hub-board",
            "firmware-flash-hub-board",
            "firmware-host-test-hub-board",
            "generated-scenario",
            "machine-edge",
            "machine-hub-board",
            "pyo3-math1-twin",
        ],
    );
    let build = &tasks["firmware-build-hub-board"];
    assert_eq!(
        build["env"]["RUNNER_GUESTS"].as_str(),
        Some("math1-trigger=@edge-toolkit/et-ws-wasi-math1-sender"),
    );
    let run = build["run"].as_str().unwrap();
    assert!(run.contains("mise -E rust run build-firmware-pico-plus2w"));
    // The twin's module too, since it is fetched from the board's hub.
    assert!(run.contains("$PWD/modules/pyo3/math1"));
    let flash = toml::Value::from("firmware-flash-hub-board");
    assert_eq!(
        tasks["machine-hub-board"]["depends"].as_array().unwrap(),
        std::slice::from_ref(&flash),
    );
    assert_eq!(
        tasks["pyo3-math1-twin"]["env"]["WS_SERVER_URL"].as_str(),
        Some("ws://et-hub-board.local:8080/ws"),
    );
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();
    assert!(readme.contains("## Load The Hub Onto `hub-board`"));
    assert!(readme.contains("The board runs no OpenObserve"));
}

#[test]
fn dekit_and_process_compose_supervise_only_the_runners_off_the_board() {
    for (format, file, key) in [
        (OutputType::Dekit, "dekit.yaml", "tasks"),
        (OutputType::ProcessCompose, "process-compose.yaml", "processes"),
    ] {
        let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), MIXED, format);
        assert_eq!(outcome, "");
        let written: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(output_dir.join(file)).unwrap()).unwrap();
        let names = written[key].as_mapping().unwrap().keys().collect::<Vec<_>>();
        assert_eq!(names, [&serde_yaml::Value::from("pyo3-math1-twin")]);
        let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();
        assert!(readme.contains("On `hub-board`:\n\n```bash\nmise run firmware-flash-hub-board\n```"));
    }
}

#[test]
fn a_format_that_ships_images_is_refused_a_device() {
    for format in [OutputType::DockerCompose, OutputType::K3s] {
        let (_root, _output_dir, outcome) = generate_in(tempdir().unwrap(), MIXED, format);
        assert_eq!(
            outcome,
            format!(
                r#"Machine "hub-board" names a device, which {} cannot deliver; only mise-task formats can"#,
                format.name(),
            ),
        );
    }
}

#[test]
fn a_board_off_the_hub_s_machine_runs_its_runners_against_that_hub() {
    // The hub on a machine with mise, and the wasi trigger on a board of its own.
    let runner_board = concat!(
        "  - name: \"runner-board\"\n    address: \"10.0.0.3\"\n    device: \"pico-plus2\"\n",
        "    agents: [\"math1-trigger\"]\n  - name: \"edge\"",
    );
    let swapped = MIXED
        .replace(r#"device: "pico-plus2""#, "")
        .replace("  - name: \"edge\"", runner_board);
    let swapped = swapped.replacen(r#"agents: ["math1-trigger"]"#, "agents: []", 1);
    let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), &swapped, OutputType::Mise);
    assert_eq!(outcome, "");
    let config: toml::Table = toml::from_str(&fs::read_to_string(output_dir.join("mise.toml")).unwrap()).unwrap();
    let tasks = config["tasks"].as_table().unwrap();
    let build = &tasks["firmware-build-runner-board"];
    assert_eq!(build["env"]["HUB_ADDRESS"].as_str(), Some("et-hub-board.local:8080"));
    assert_eq!(
        build["env"]["CARGO_TARGET_DIR"].as_str(),
        Some("target/firmware/runner-board"),
    );
    assert_eq!(build["env"]["MODULES_ROOT"].as_str(), Some(""));
    assert_eq!(
        build["env"]["RUNNER_GUESTS"].as_str(),
        Some("math1-trigger=@edge-toolkit/et-ws-wasi-math1-sender"),
    );
    // Only the runner's own module is built in, since the board serves nothing.
    let run = build["run"].as_str().unwrap();
    assert!(run.contains("$PWD/modules/wasi/wasi-math1-sender"));
    assert!(!run.contains("pyo3-math1"));
    let flash = tasks["firmware-flash-runner-board"]["run"].as_str().unwrap();
    assert!(flash.ends_with("target/firmware/runner-board/thumbv8m.main-none-eabihf/release/et-ws-server-firmware"));
    assert!(!tasks.contains_key("firmware-host-test-runner-board"));
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();
    assert!(readme.contains("## Load The Runners Onto `runner-board`"));
    assert!(readme.contains("the runners join the one at `ws://et-hub-board.local:8080/ws`"));
}

#[test]
fn a_board_off_the_hub_s_machine_with_no_runner_is_refused() {
    let idle = MIXED
        .replace(r#"device: "pico-plus2""#, "")
        .replace(r#"address: "10.0.0.2""#, "address: \"10.0.0.2\"\n    device: \"pico2\"")
        .replace(r#"agents: ["pyo3-math1-twin"]"#, "agents: []");
    let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), &idle, OutputType::Mise);
    assert_eq!(
        outcome,
        concat!(
            r#"Machine "edge" is a Raspberry Pi Pico 2 W with no runner placed on it, "#,
            "and off the hub's machine it runs only those",
        ),
    );
    assert!(!output_dir.join("mise.toml").exists());
}

#[test]
fn a_board_as_a_machine_refuses_what_its_firmware_cannot_run() {
    let pico2 = MIXED.replace(r#"device: "pico-plus2""#, r#"device: "pico2""#);
    let pyo3_on_board = MIXED
        .replace(r#"["math1-trigger"]"#, "[swapped]")
        .replace(r#"["pyo3-math1-twin"]"#, r#"["math1-trigger"]"#)
        .replace("[swapped]", r#"["pyo3-math1-twin"]"#);
    let limited = MIXED.replacen(
        "    resources:",
        "    limits:\n      memory: \"64m\"\n    resources:",
        1,
    );
    let scheduled = MIXED.replacen(
        "    resources:",
        "    schedule:\n      cron: \"0 * * * *\"\n    resources:",
        1,
    );
    let published = format!("{MIXED}artifact_source: \"published\"\n");
    let shared = format!("{MIXED}services:\n  hub:\n    machines: [\"hub-board\", \"edge\"]\n");
    let plus = "The Pimoroni Pico Plus 2 W firmware cannot deploy a scenario that";
    for (input, format, refusal) in [
        (
            pico2,
            OutputType::Mise,
            "The Raspberry Pi Pico 2 W firmware cannot deploy a scenario that starts a runner".to_owned(),
        ),
        (
            pyo3_on_board,
            OutputType::Mise,
            r#"Agent "pyo3-math1-twin" names the "pyo3" runner, but the Pimoroni Pico Plus 2 W firmware runs only wasi"#
                .to_owned(),
        ),
        (limited, OutputType::Mise, format!("{plus} sets limits on a runner")),
        (
            scheduled,
            OutputType::ProcessCompose,
            format!("{plus} schedules a runner"),
        ),
        (published, OutputType::Mise, format!("{plus} uses published artifacts")),
        (
            shared,
            OutputType::Mise,
            format!("{plus} runs a hub on another machine too"),
        ),
    ] {
        let (_root, output_dir, outcome) = generate_in(tempdir().unwrap(), &input, format);
        assert!(outcome.starts_with(&refusal));
        assert!(!output_dir.join("mise.toml").exists());
    }
}
