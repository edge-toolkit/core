#![cfg(test)]

use std::path::Path;

use et_cli::{
    ScenarioModules, docker_image_module_paths, generate_deployment, hub_service_ws_url, hub_ws_url,
    module_package_json, regenerate_verification, scenario_dockerfile_path, scenario_module_paths, wrap_module_paths,
};
use et_path::absolute_from;
use fs_err as fs;
use pretty_assertions::assert_eq;
use serde::Deserialize as _;
use tempfile::tempdir;

/// The one input line that switches a scenario from building what it runs to addressing the releases.
const PUBLISHED: &str = "artifact_source: \"published\"\n";

/// A scenario whose agent declares extra runner environment, which every format has to carry.
const WITH_RUNNER_ENV: &str = r#"cluster_name: "runner-env"
agents:
  - name: "math1-twin"
    runner: "wasi"
    env:
      OTLP_COLLECTOR_URL: "http://host:5080/api/default/v1"
      RUST_LOG: debug
    resources:
      - type: "wasi-math1"
"#;

/// Lay out a `verification/` tree holding one scenario input, and return its root and the output directory.
///
/// Both regeneration tests below need the same four paths in the same shape and differ only in the document they write,
/// so the scaffolding lives here once. The temp root is returned alongside them because dropping it deletes the tree,
/// so the caller has to keep it alive for the length of the test.
fn scenario_tree(input: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let test_root = tempdir().unwrap();
    let verification_root = test_root.path().join("verification");
    let input_dir = verification_root.join("local/input");
    let output_dir = verification_root.join("local/output/cluster");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("cluster.yaml"), input).unwrap();
    (test_root, verification_root, output_dir)
}

/// Write `input` as a scenario input file and return the error that generating from it produces.
///
/// Every rejection test below needs the same scaffolding -- a temp root, an input and output directory, the YAML
/// written out -- and differs only in the document and the message it expects, so the scaffolding lives here once.
fn deployment_error_for(input: &str) -> String {
    let test_root = tempdir().unwrap();
    let input_dir = test_root.path().join("input");
    let output_dir = test_root.path().join("output");
    fs::create_dir_all(&input_dir).unwrap();

    let input_file = input_dir.join("cluster.yaml");
    fs::write(&input_file, input).unwrap();

    generate_deployment(&input_file, &output_dir, None)
        .unwrap_err()
        .to_string()
}

#[test]
fn generate_deployment_rejects_unsupported_deployment_type() {
    // Rejected while the input is read rather than by a check further in, which is what makes the error name the field
    // and the line it is on instead of describing a value the generator could not use.
    let error = deployment_error_for(
        r#"cluster_name: "test-cluster"
deployment_type: yaml
agents: []
"#,
    );

    assert!(error.contains("yaml") && error.contains("mise"), "got: {error}");
}

#[test]
fn generate_deployment_rejects_a_cluster_name_that_is_not_an_rfc_1123_label() {
    // The name reaches a shell in the generated README (`scenario=<name>`) and a Kubernetes namespace in `k3s.yaml`, so
    // anything outside the label alphabet is either an injection vector or a manifest the API server rejects. A `;` is
    // the shell half of that in its shortest form.
    let error = deployment_error_for(
        r#"cluster_name: "oops; echo pwned"
deployment_type: "mise"
agents: []
"#,
    );

    assert!(
        error.contains("RFC 1123") && error.contains(';'),
        "expected an invalid-name error naming the character, got: {error}",
    );
}

#[test]
fn generate_deployment_rejects_a_runner_named_after_a_generated_task() {
    // `ws-server` is the hub's own task and compose service. Left unchecked the runner would replace it, and the
    // deployment would come up with nothing to connect to rather than reporting a problem.
    let error = deployment_error_for(
        r#"cluster_name: "name-collision"
deployment_type: "mise"
agents:
  - name: "ws-server"
    runner: "web"
    resources:
      - type: "math1"
"#,
    );

    assert!(
        error.contains("ws-server") && error.contains("already uses"),
        "expected a reserved-name error, got: {error}",
    );
}

#[test]
fn generate_deployment_rejects_a_runner_name_that_is_not_an_rfc_1123_label() {
    // The runner name is handed to `mise run` in the dekit deployment, where a leading `-` makes it a flag rather than
    // a task, and it also names a compose service and Kubernetes objects.
    let error = deployment_error_for(
        r#"cluster_name: "flag-name"
agents:
  - name: "--help"
    runner: "web"
    resources:
      - type: "math1"
"#,
    );

    assert!(error.contains("--help") && error.contains("RFC 1123"));
}

#[test]
fn generate_deployment_rejects_two_runners_with_the_same_name() {
    // Two agents sharing a name derive one runner name; mise would keep the last task inserted under it and compose
    // would emit a duplicate service key, so one of the two runners would silently vanish.
    let error = deployment_error_for(
        r#"cluster_name: "name-collision"
deployment_type: "mise"
agents:
  - name: "twin"
    runner: "web"
    resources:
      - type: "math1"
  - name: "twin"
    runner: "web"
    resources:
      - type: "math1-sender"
"#,
    );

    assert!(
        error.contains("twin") && error.contains("more than once"),
        "expected a duplicate-name error, got: {error}",
    );
}

#[test]
fn docker_image_module_paths_include_static_root_module() {
    let paths = docker_image_module_paths(&["face-detection".to_string()], true, &[]).unwrap();

    assert!(paths.is_sorted(), "{paths:?}");
    assert!(paths.contains(&"/app/services/ws-server/static".to_string()));
    assert!(paths.contains(&"/app/services/ws-wasm-agent".to_string()));
    assert!(paths.contains(&"/app/data/model-modules/model-face1".to_string()));
    assert!(paths.contains(&"/app/node_modules/onnxruntime-web".to_string()));
    assert!(!paths.contains(&"/app/node_modules/pyodide".to_string()));
    assert!(paths.contains(&"/app/modules/web/face-detection".to_string()));
}

#[test]
fn a_headless_image_is_given_neither_the_page_nor_what_the_page_imports() {
    // face-detection's own model still comes, because the module declares it. What goes is the page and everything
    // only its `package.json` names -- the agent included, which face-detection links in rather than loads -- since a
    // cluster nobody opens loads none of them.
    let paths = docker_image_module_paths(&["face-detection".to_string()], false, &[]).unwrap();

    assert!(
        !paths.contains(&"/app/services/ws-server/static".to_string()),
        "{paths:?}",
    );
    assert!(!paths.contains(&"/app/node_modules/stats-gl".to_string()), "{paths:?}");
    assert!(!paths.contains(&"/app/services/ws-wasm-agent".to_string()), "{paths:?}");
    assert!(paths.contains(&"/app/data/model-modules/model-face1".to_string()));
    assert!(paths.contains(&"/app/modules/web/face-detection".to_string()));
}

#[test]
fn scenario_module_paths_include_selected_modules_and_dependencies() {
    let project_root = edge_toolkit::config::get_project_root();
    let ws_server_dir = project_root.join("services/ws-server");
    let modules = ["face-detection".to_string(), "har1".to_string()];
    let paths = scenario_module_paths(&ScenarioModules::new(&ws_server_dir, &modules, true)).unwrap();

    // The agent, onnxruntime-web and stats-gl are here because the hub's own page declares them, not because either
    // scenario module does. A deployment that omitted them served a page whose first import 404d. The list is sorted,
    // so where each was first reached in resolution does not show.
    assert_eq!(
        paths,
        vec![
            "$(cargo run --quiet -p et-cli -- npm-module-path --package onnxruntime-web)".to_string(),
            "$(cargo run --quiet -p et-cli -- npm-module-path --package stats-gl)".to_string(),
            "../../data/model-modules/model-face1".to_string(),
            "../../data/model-modules/model-har-motion1".to_string(),
            "../../modules/web/face-detection".to_string(),
            "../../modules/web/har1".to_string(),
            "../ws-wasm-agent".to_string(),
            "static".to_string(),
        ],
    );
    assert!(!paths.contains(&"../../modules/web".to_string()));
    assert!(!paths.contains(&"../../modules/web/data1".to_string()));
}

#[test]
fn the_hub_page_brings_its_own_runtimes_even_when_the_scenario_declares_no_modules() {
    // The regression this pins: `static` and the agent used to be prepended as bare paths, so the runtimes
    // `static/package.json` declares were never resolved. `default` declares no modules at all, which makes it the
    // scenario where nothing else would have pulled them in.
    let project_root = edge_toolkit::config::get_project_root();
    let ws_server_dir = project_root.join("services/ws-server");
    let paths = scenario_module_paths(&ScenarioModules::new(&ws_server_dir, &[], true)).unwrap();

    assert!(paths.contains(&"static".to_string()));
    assert!(paths.contains(&"../ws-wasm-agent".to_string()));
    // Resolved when the task runs, because the layout mise's npm backend produces is not knowable here.
    let onnx = "$(cargo run --quiet -p et-cli -- npm-module-path --package onnxruntime-web)".to_string();
    let stats = "$(cargo run --quiet -p et-cli -- npm-module-path --package stats-gl)".to_string();
    assert!(paths.contains(&onnx), "hub page imports onnxruntime-web: {paths:?}");
    assert!(paths.contains(&stats), "hub page imports stats-gl: {paths:?}");
}

#[test]
fn scenario_module_paths_include_pyface1_python_runtime_dependencies() {
    let project_root = edge_toolkit::config::get_project_root();
    let ws_server_dir = project_root.join("services/ws-server");
    let modules = ["pyface1".to_string()];
    let paths = scenario_module_paths(&ScenarioModules::new(&ws_server_dir, &modules, true)).unwrap();

    assert!(paths.contains(&"../../modules/web/pyface1".to_string()));
    assert!(paths.contains(&"../../data/model-modules/model-face1".to_string()));
    assert!(paths.contains(&"$(cargo run --quiet -p et-cli -- npm-module-path --package onnxruntime-web)".to_string()));
    // pyface1 calls `micropip.install`, so it needs the full GitHub-release distribution rather than the npm one.
    assert!(paths.contains(&"$(mise where http:pyodide)".to_string()));
}

#[test]
fn module_package_json_reads_pyproject_ws_module_dependencies() {
    let test_root = tempdir().unwrap();
    let module_dir = test_root.path().join("python-module");
    fs::create_dir_all(&module_dir).unwrap();
    fs::write(
        module_dir.join("pyproject.toml"),
        r#"[project]
name = "et-ws-python-module"

[tool.ws-module.dependencies]
et-model-face1 = "*"
onnxruntime-web = "*"
"#,
    )
    .unwrap();

    let package = module_package_json(&module_dir).unwrap();

    assert_eq!(package.name.as_deref(), Some("et-ws-python-module"));
    assert_eq!(
        package.dependencies.get("et-model-face1").map(String::as_str),
        Some("*"),
    );
    assert_eq!(
        package.dependencies.get("onnxruntime-web").map(String::as_str),
        Some("*"),
    );
}

#[test]
fn module_package_json_reads_cargo_ws_module_dependencies() {
    let test_root = tempdir().unwrap();
    let module_dir = test_root.path().join("rust-module");
    fs::create_dir_all(&module_dir).unwrap();
    fs::write(
        module_dir.join("Cargo.toml"),
        r#"[package]
name = "et-ws-rust-module"
version = "0.1.0"
edition = "2024"

[package.metadata.ws-module.dependencies]
et-model-har-motion1 = "*"
"#,
    )
    .unwrap();

    let package = module_package_json(&module_dir).unwrap();

    assert_eq!(package.name.as_deref(), Some("et-ws-rust-module"));
    assert_eq!(
        package.dependencies.get("et-model-har-motion1").map(String::as_str),
        Some("*"),
    );
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "one assertion per generated deployment file, checked in sequence"
)]
fn regenerate_verification_generates_all_deployment_types() {
    let (_test_root, verification_root, output_dir) = scenario_tree(
        r#"cluster_name: "manifest-cluster"
deployment_type: "mise"
agents:
  - name: "camera"
    resources:
      - type: "face-detection"
"#,
    );
    let input_file = verification_root.join("local/input/cluster.yaml");

    let regenerated = regenerate_verification(&verification_root, None).unwrap();

    assert_eq!(regenerated.len(), 1);
    assert_eq!(regenerated[0].input_file, input_file);
    assert_eq!(regenerated[0].output_dir, output_dir);
    assert_eq!(regenerated[0].summary.cluster_name, "manifest-cluster");
    assert!(output_dir.join("mise.toml").exists());
    assert!(output_dir.join("compose.yaml").exists());
    assert!(output_dir.join("k3s.yaml").exists());
    assert!(output_dir.join("dekit.yaml").exists());
    assert!(output_dir.join("README.md").exists());
    let mise = fs::read_to_string(output_dir.join("mise.toml")).unwrap();
    assert!(mise.contains("MODULES_PATHS=\""));
    assert!(mise.contains("export MODULES_PATHS\n"));
    // The path list is assembled by appending to the variable, never by continuing the line with a trailing `\`. A `\`
    // inside a line is a Windows path, such as a module directory on another drive than the repository.
    assert!(
        !mise.lines().any(|line| line.trim_end().ends_with('\\')),
        "generated mise.toml must carry no line-continuations",
    );
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();
    assert!(readme.contains("`mise.toml`"));
    assert!(readme.contains("`compose.yaml`"));
    assert!(readme.contains("mise run generated-scenario"));
    assert!(readme.contains("docker compose up"));
    assert!(readme.contains("kubectl apply -f k3s.yaml"));
    assert!(readme.contains("dekit up"));
    // Every format's section is written into the one file, so two of them sharing a subheading would repeat it --
    // markdownlint's MD024, reported against every committed verification README.
    let headings: Vec<&str> = readme.lines().filter(|line| line.starts_with('#')).collect();
    let unique: std::collections::BTreeSet<&str> = headings.iter().copied().collect();
    assert_eq!(headings.len(), unique.len());
}

/// Generate `input` as a dekit deployment alone, returning the temp root, its output dir and the parsed file.
fn dekit_deployment(input: &str) -> (tempfile::TempDir, std::path::PathBuf, serde_yaml::Value) {
    let test_root = tempdir().unwrap();
    let input_file = test_root.path().join("cluster.yaml");
    let output_dir = test_root.path().join("output");
    fs::write(&input_file, input).unwrap();
    let _summary = generate_deployment(&input_file, &output_dir, Some(et_cli::OutputType::Dekit)).unwrap();
    let text = fs::read_to_string(output_dir.join("dekit.yaml")).unwrap();
    let config = serde_yaml::from_str(&text).unwrap();
    (test_root, output_dir, config)
}

/// A task's `deps`, empty when it declares none.
fn task_deps(task: &serde_yaml::Value) -> Vec<&str> {
    task.get("deps")
        .and_then(serde_yaml::Value::as_sequence)
        .map_or_default(|deps| deps.iter().map(|dep| dep.as_str().unwrap()).collect())
}

#[test]
fn every_dekit_task_runs_a_task_of_the_mise_toml_written_beside_it() {
    // The tasks are views onto the mise tasks, so each has to name one that exists -- including when dekit is the only
    // format asked for, which is why `mise.toml` is written with it.
    let (_test_root, output_dir, config) = dekit_deployment(WITH_RUNNER_ENV);
    let mise: toml::Table = toml::from_str(&fs::read_to_string(output_dir.join("mise.toml")).unwrap()).unwrap();
    let tasks = config["tasks"].as_mapping().unwrap();

    // The collector, the hub and the runner start on `dekit up`; the one listed last, the browser opener, waits to be
    // asked.
    let names: Vec<&str> = tasks.keys().map(|name| name.as_str().unwrap()).collect();
    assert_eq!(names[..3], ["openobserve", "ws-server", "math1-twin"]);
    assert_eq!(names.len(), 4);
    for (index, (name, task)) in tasks.iter().enumerate() {
        let name = name.as_str().unwrap();
        let cmd: Vec<&str> = task["cmd"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|arg| arg.as_str().unwrap())
            .collect();
        assert_eq!(cmd, ["mise", "run", name]);
        assert!(mise["tasks"].get(name).is_some());
        assert_eq!(
            task.get("autostart").and_then(serde_yaml::Value::as_bool),
            (index < 3).then_some(true),
        );
    }
}

#[test]
fn dekit_starts_each_process_once_what_it_talks_to_is_ready() {
    // The point of dekit over a plain process list: a runner that asks the hub for its module before the hub listens
    // is a lost run, so each waits on the health endpoint of what it talks to, the same edges compose gates on.
    let (_test_root, output_dir, config) = dekit_deployment(WITH_RUNNER_ENV);
    let tasks = &config["tasks"];

    assert_eq!(task_deps(&tasks["openobserve"]), Vec::<&str>::new());
    assert_eq!(
        tasks["openobserve"]["ready"]["http"].as_str(),
        Some("http://localhost:5080/healthz"),
    );
    assert_eq!(task_deps(&tasks["ws-server"]), ["openobserve"]);
    assert_eq!(
        tasks["ws-server"]["ready"]["http"].as_str(),
        Some("http://localhost:8080/health"),
    );
    assert_eq!(task_deps(&tasks["math1-twin"]), ["ws-server"]);
    // Stopped through Docker, since an interrupt that never reaches the container leaves it holding the port.
    let stop: Vec<&str> = tasks["openobserve"]["stop"]["cmd"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    // Named after the scenario, so the stop cannot reach another collector on the same Docker daemon, and the same
    // name the mise task starts the container under.
    assert_eq!(stop, ["docker", "stop", "openobserve-runner-env"]);
    let mise = fs::read_to_string(output_dir.join("mise.toml")).unwrap();
    assert!(mise.contains("container=openobserve-runner-env\n"));
    assert_eq!(config["defaults"]["stop"].as_str(), Some("SIGINT"));
}

#[test]
fn a_dekit_only_readme_still_lists_the_mise_toml_it_runs() {
    let (_test_root, output_dir, _config) = dekit_deployment(WITH_RUNNER_ENV);
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();

    assert!(readme.contains("Files: `mise.toml`, `dekit.yaml`."));
    assert!(readme.contains("dekit up"));
    assert!(!readme.contains("## Run With Mise"));
}

/// The generated manifests describe the whole scenario and keep the credential out of the file.
///
/// The credential half is the point of the `envFrom` assertion: the value lives in the uncommitted env file and reaches
/// the pods through a `Secret` the operator creates, so a regression that inlined it would put a password into a
/// committed tree. Asserting the literal is absent is what catches that. Regenerate one k3s scenario and return its
/// output directory.
///
/// The two tests below assert on different halves of the same manifest, so the generation lives here once. The temp
/// root comes back alongside the directory because dropping it deletes the tree.
fn k3s_scenario() -> (tempfile::TempDir, std::path::PathBuf) {
    k3s_scenario_with("")
}

/// Generate the k3s scenario above with `extra` spliced into its input, for the tests that vary one field.
///
/// Split from `k3s_scenario` rather than written out a second time, so the two image sources are generated from the
/// same scenario and any difference the tests below assert on is the field and nothing else.
fn k3s_scenario_with(extra: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let (test_root, verification_root, output_dir) = scenario_tree(&format!(
        r#"cluster_name: "k3s-cluster"
deployment_type: "k3s"
{extra}agents:
  - name: "math1-twin"
    runner: "wasi"
    resources:
      - type: "wasi-math1"
"#
    ));

    let _regenerated = regenerate_verification(&verification_root, None).unwrap();
    (test_root, output_dir)
}

/// Generate the k3s scenario with `extra` spliced in and return the two files a rendering is judged by.
///
/// The temp root is dropped here rather than handed back, because both files are read before it goes.
fn k3s_manifest_and_readme(extra: &str) -> (String, String) {
    let (_test_root, output_dir) = k3s_scenario_with(extra);
    let manifest = fs::read_to_string(output_dir.join("k3s.yaml")).unwrap();
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();
    (manifest, readme)
}

#[test]
fn the_artifact_source_decides_whether_runner_images_are_pulled() {
    // Both renderings in one test, because what matters is the contrast: the same scenario has to come out naming a
    // runner the node holds under one source and one the cluster fetches under the other.
    let (local_manifest, local_readme) = k3s_manifest_and_readme("");
    let (published_manifest, published_readme) = k3s_manifest_and_readme(PUBLISHED);

    assert!(
        local_manifest.contains("image: et-ws-wasi-runner:latest"),
        "an unqualified name is what a node resolves from its own images: {local_manifest}",
    );
    assert!(
        !local_manifest.contains("ghcr.io"),
        "nothing is pulled: {local_manifest}",
    );
    assert!(
        local_readme.contains("docker build -t et-ws-wasi-runner:latest"),
        "the README has to say how to produce it: {local_readme}",
    );

    assert!(
        published_manifest.contains("image: ghcr.io/edge-toolkit/core/et-ws-wasi-runner:latest"),
        "the cluster pulls the runner: {published_manifest}",
    );
    // The scenario image stays unqualified whichever source is asked for: it carries this deployment's own module set,
    // so there is no published copy of it to name.
    assert!(
        published_manifest.contains("image: et-ws-server-k3s-cluster:latest"),
        "the scenario image is still local: {published_manifest}",
    );
    assert!(
        !published_readme.contains("docker build -t et-ws-wasi-runner:latest"),
        "nothing is built for a pulled image: {published_readme}",
    );
    // The scenario Dockerfile names the released hub, so the build is handed no hub of its own.
    assert!(
        !published_readme.contains("hub=") && published_readme.contains("onto the released hub image"),
        "the hub reaches the scenario build from the registry: {published_readme}",
    );
}

#[test]
fn an_agents_declared_env_reaches_every_deployment_format() {
    // One declaration in the input, three renderings. A format that dropped it would leave a runner configured in two
    // deployments out of three, which only shows up when that deployment is run. `env:` belongs to the agent, not the
    // cluster, so this is a whole input rather than a spliced line.
    let (_test_root, verification_root, output_dir) = scenario_tree(WITH_RUNNER_ENV);
    let _regenerated = regenerate_verification(&verification_root, None).unwrap();
    let mise = fs::read_to_string(output_dir.join("mise.toml")).unwrap();
    let compose = fs::read_to_string(output_dir.join("compose.yaml")).unwrap();
    let manifest = fs::read_to_string(output_dir.join("k3s.yaml")).unwrap();

    assert!(mise.contains("RUST_LOG = \"debug\""), "mise task env: {mise}");
    assert!(compose.contains("RUST_LOG: debug"), "compose service env: {compose}");
    assert!(manifest.contains("- name: RUST_LOG"), "k3s container env: {manifest}");

    // The derived pair is still there, and still first, so the declared entries add rather than replace.
    for rendered in [&mise, &compose, &manifest] {
        assert!(
            rendered.contains("RUNNER_MODULE"),
            "still wired to its module: {rendered}",
        );
        assert!(rendered.contains("WS_SERVER_URL"), "still wired to its hub: {rendered}");
        assert!(rendered.contains("http://host:5080/api/default/v1"), "{rendered}");
    }
}

#[test]
fn generate_deployment_rejects_an_agent_overriding_derived_runner_env() {
    // Letting it win would generate files describing one deployment whose runners join another; letting the derived
    // value win would silently ignore what the scenario asked for. Neither is worth allowing.
    let error = deployment_error_for(
        r#"cluster_name: "derived-env"
agents:
  - name: "twin"
    runner: "web"
    env:
      WS_SERVER_URL: "ws://elsewhere:8080/ws"
    resources:
      - type: "math1"
"#,
    );

    assert!(
        error.contains("WS_SERVER_URL") && error.contains("must own"),
        "expected a reserved-env error, got: {error}",
    );
}

#[test]
fn the_scenario_dockerfile_path_stays_relative_however_shallow_the_output_dir() {
    // A single-component directory has a parent, and it is the empty path rather than `None`. Prefixing it blindly
    // yields `/$scenario/Dockerfile`, an absolute path to a directory nobody has -- and the README hands that straight
    // to `docker build -f`.
    assert_eq!(
        scenario_dockerfile_path(Path::new("my-scenario")),
        "$scenario/Dockerfile",
    );
    assert_eq!(
        scenario_dockerfile_path(Path::new("verification/local/output/math1")),
        "verification/local/output/$scenario/Dockerfile",
    );
}

/// The hub's `MODULES_PATHS` in the `compose.yaml` under `output_dir`, as YAML reads it back.
///
/// Parsed rather than matched as text, because how the value is spelled -- folded, quoted, or on one line -- is what
/// these tests are checking, and only a parse says what it spells. A line continuation is refused on the way.
fn compose_modules_paths(output_dir: &std::path::Path) -> String {
    let text = fs::read_to_string(output_dir.join("compose.yaml")).unwrap();
    // A trailing `\` only: a `\` inside a line is a Windows path, such as a build context on another drive.
    assert!(
        !text.lines().any(|line| line.trim_end().ends_with('\\')),
        "no line continuations survive: {text}",
    );
    let compose: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
    compose["services"]["ws-server"]["environment"]["MODULES_PATHS"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn the_wrapped_module_list_folds_back_into_one_comma_separated_value() {
    // The list is wrapped to stay inside the line limit, and it is wrapped by YAML folding rather than by a trailing
    // `\`, which the repository bans. Folding is only correct if the breaks come back as separators the server accepts,
    // so this parses the generated file rather than trusting the spelling. Two modules, so there is a break to fold.
    let (_test_root, verification_root, output_dir) = scenario_tree(
        r#"cluster_name: "folded"
agents:
  - name: "math1-twin"
    runner: "wasi"
    resources:
      - type: "wasi-math1"
  - name: "math1-trigger"
    runner: "wasi"
    resources:
      - type: "wasi-math1-sender"
"#,
    );
    let _regenerated = regenerate_verification(&verification_root, None).unwrap();
    let paths = compose_modules_paths(&output_dir);

    assert!(!paths.contains('\n'), "folded to a single line: {paths}");
    let segments: Vec<&str> = paths.split(',').map(str::trim).collect();
    assert_eq!(
        segments,
        ["/app/modules/wasi/wasi-math1", "/app/modules/wasi/wasi-math1-sender"],
    );
}

#[test]
fn a_single_module_path_is_still_a_closed_quoted_value() {
    // One path has no break to fold, and was once written as the opening line of a fold with nothing to close it.
    let (_test_root, output_dir) = k3s_scenario_with("");
    assert_eq!(compose_modules_paths(&output_dir), "/app/modules/wasi/wasi-math1");
}

#[test]
fn the_artifact_source_decides_what_the_compose_stack_builds() {
    let (_local_root, local_dir) = k3s_scenario_with("");
    let (_published_root, published_dir) = k3s_scenario_with(PUBLISHED);
    let local = fs::read_to_string(local_dir.join("compose.yaml")).unwrap();
    let published = fs::read_to_string(published_dir.join("compose.yaml")).unwrap();

    assert!(
        local.contains("hub-image-build:") && local.contains("hub: service:hub-image-build"),
        "a local stack builds the hub it layers onto: {local}",
    );
    assert!(
        local.contains("dockerfile: services/ws-wasi-runner/Dockerfile"),
        "and builds its runners: {local}",
    );

    assert!(
        !published.contains("hub-image-build"),
        "a published stack has no hub to build: {published}",
    );
    // The scenario Dockerfile names the released hub itself, so there is no hub context to hand it.
    assert!(!published.contains("hub: "), "and hands its build no hub: {published}");
    let dockerfile = fs::read_to_string(published_dir.join("Dockerfile")).unwrap();
    assert!(
        dockerfile.contains("\nFROM ghcr.io/edge-toolkit/core/et-ws-server:latest\n")
            && !dockerfile.contains("FROM hub"),
        "it layers onto the released hub: {dockerfile}",
    );
    let local_dockerfile = fs::read_to_string(local_dir.join("Dockerfile")).unwrap();
    assert!(
        local_dockerfile.contains("\nFROM hub\n"),
        "a local one onto its own: {local_dockerfile}",
    );
    assert!(dockerfile.ends_with("\nUSER 10001\n") && local_dockerfile.ends_with("\nUSER 10001\n"));
    assert!(
        published.contains("image: ghcr.io/edge-toolkit/core/et-ws-wasi-runner:latest"),
        "and pulls its runners: {published}",
    );
    // The scenario's own image is the one thing still built, because no release can carry its module set.
    assert!(
        published.matches("    build:\n").count() == 1 && !published.contains("services/ws-wasi-runner/Dockerfile"),
        "leaving only the scenario image to build: {published}",
    );
}

/// Generate `input` as a published scenario, returning its root and each generated file's text by name.
fn published_files(input: &str) -> (tempfile::TempDir, std::collections::BTreeMap<String, String>) {
    let (test_root, verification_root, output_dir) = scenario_tree(&format!("{input}{PUBLISHED}"));
    let _regenerated = regenerate_verification(&verification_root, None).unwrap();
    let files = fs::read_dir(&output_dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(&path).unwrap())
        })
        .collect();
    (test_root, files)
}

#[test]
fn a_published_scenario_image_fetches_its_modules_and_builds_from_its_own_directory() {
    let (_root, files) = published_files(
        r#"cluster_name: "released"
agents:
  - name: "twin"
    runner: "wasi"
    resources:
      - type: "wasi-math1"
"#,
    );

    let dockerfile = &files["Dockerfile"];
    assert!(dockerfile.contains("FROM docker.io/library/node:22-bookworm-slim AS released\n"));
    assert!(dockerfile.contains("ENV STAGE_PACKAGE=\"@edge-toolkit/et-ws-wasi-math1\"\n"));
    assert!(dockerfile.contains("RUN --mount=type=secret,id=gh_token,env=GITHUB_TOKEN bash <<'EOF'\n"));
    assert!(dockerfile.contains("COPY --from=released --chown=10001:10001 /staged/app /app\n"));
    assert!(!dockerfile.contains("COPY --chown=10001:10001 services/"));

    // No context or Dockerfile is named, so compose's defaults stand: this directory, and the Dockerfile in it.
    let compose = &files["compose.yaml"];
    assert!(compose.contains("    build:\n      secrets:\n"));
    assert!(compose.contains("      secrets:\n        - gh_token\n"));
    assert_eq!(files["Dockerfile.dockerignore"].lines().last(), Some("*"));
    assert!(compose.ends_with("secrets:\n  gh_token:\n    environment: GITHUB_TOKEN\n"));

    let readme = &files["README.md"];
    // Built from this directory, so docker's own default names the Dockerfile.
    assert!(!readme.contains("dockerfile="));
    assert!(readme.contains(" --secret id=gh_token,env=GITHUB_TOKEN -t \"$image\" .\n"));

    // No path is relative, so nothing reaches out of the deployment directory someone with only the releases has.
    for (name, text) in &files {
        assert!(
            !text.contains("..") && !text.contains("./"),
            "{name} names a relative path",
        );
    }
}

#[test]
fn a_published_scenario_with_no_modules_of_its_own_needs_no_token() {
    let (_root, files) = published_files("cluster_name: \"bare\"\n");

    assert!(!files["Dockerfile"].contains("AS released"));
    assert!(!files["compose.yaml"].contains("context:"));
    assert!(!files["compose.yaml"].contains("secrets:"));
    let compose: serde_yaml::Value = serde_yaml::from_str(&files["compose.yaml"]).unwrap();
    assert_eq!(compose["services"]["ws-server"]["build"].as_str(), Some("."));
    assert!(files["README.md"].contains("From this directory:\n\n```bash\nscenario=bare\n"));
}

#[test]
fn a_published_scenario_staging_a_mise_tool_still_builds_from_the_repository() {
    // A mise-provisioned package is staged from the repository's own pins, which only a checkout has.
    let (root, files) = published_files(
        "cluster_name: \"pinned\"\nagents:\n  - name: \"face\"\n    resources:\n      - type: \"pyface1\"\n",
    );

    assert!(files["Dockerfile"].contains("FROM docker.io/library/debian:bookworm-slim AS deps\n"));
    // Resolved as compose resolves it, against the file's directory: relative there, or whole when the repository is
    // on another drive.
    let compose: serde_yaml::Value = serde_yaml::from_str(&files["compose.yaml"]).unwrap();
    let context = compose["services"]["ws-server"]["build"]["context"].as_str().unwrap();
    let output_dir = root.path().join("verification/local/output/cluster");
    assert_eq!(
        absolute_from(&output_dir, Path::new(context)),
        edge_toolkit::config::get_project_root(),
    );
    // Its own module is still a release, so the token is needed even though the build runs from the checkout.
    assert!(files["README.md"].contains("the build pulls. From the repository root,\nwith `GITHUB_TOKEN` set to"));
    assert!(files["README.md"].contains(" --secret id=gh_token,env=GITHUB_TOKEN"));
}

#[test]
fn the_artifact_source_decides_whether_the_mise_deployment_builds_what_it_runs() {
    let (_local_root, local_dir) = k3s_scenario_with("");
    let (_published_root, published_dir) = k3s_scenario_with(PUBLISHED);
    let local = fs::read_to_string(local_dir.join("mise.toml")).unwrap();
    let published = fs::read_to_string(published_dir.join("mise.toml")).unwrap();

    assert!(
        local.contains("cargo run --quiet -p et-ws-wasi-runner"),
        "a local deployment compiles the runner from the workspace: {local}",
    );
    assert!(
        !local.contains("cargo:et-ws-wasi-runner"),
        "and so declares no released binary: {local}",
    );

    // The released binary is named bare, as a line of its own, so a leftover `cargo run` cannot satisfy this.
    assert!(
        published.contains("\net-ws-wasi-runner\n"),
        "a published deployment runs the released runner: {published}",
    );
    assert!(!published.contains("cargo run"), "and builds nothing: {published}");
    // Each released binary is declared as a tool, which is what puts it on `PATH` for the task above, and each waives
    // the release age. Without the waiver mise hides a release younger than a day and installs the one before it -- so
    // a deployment generated beside the publish it was made for runs the previous binary, and says nothing: resolving
    // `latest` to an older release is ordinary behaviour, not an error.
    for crate_name in ["et-ws-server", "et-ws-wasi-runner"] {
        let declared = format!("[tools.\"cargo:{crate_name}\"]\nminimum_release_age = \"0\"\nversion = \"latest\"");
        assert!(published.contains(&declared), "expected {declared} in: {published}");
    }
}

#[test]
fn regenerate_verification_emits_one_k3s_document_per_component() {
    let (_test_root, output_dir) = k3s_scenario();

    let text = fs::read_to_string(output_dir.join("k3s.yaml")).unwrap();
    let documents: Vec<serde_yaml::Value> = serde_yaml::Deserializer::from_str(&text)
        .map(|document| serde_yaml::Value::deserialize(document).unwrap())
        .collect();
    let kinds: Vec<&str> = documents
        .iter()
        .map(|document| document.get("kind").and_then(serde_yaml::Value::as_str).unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "Namespace",
            "ConfigMap",
            "PersistentVolumeClaim",
            "Deployment",
            "Service",
            "PersistentVolumeClaim",
            "Deployment",
            "Service",
            "Deployment",
        ],
        "one document per component, runners last",
    );

    // Every namespaced object names the scenario's namespace, so `kubectl apply` needs no `-n`.
    for document in documents.iter().skip(1) {
        // The Kubernetes object's own `metadata` key, not the cargo subcommand the rule exists to keep out.
        // ast-grep-ignore: no-metadata-literal
        let namespace = document.get("metadata").and_then(|meta| meta.get("namespace"));
        assert_eq!(
            namespace.and_then(serde_yaml::Value::as_str),
            Some("et-k3s-cluster"),
            "every object after the Namespace carries it: {document:?}",
        );
    }
}

#[test]
fn regenerate_verification_keeps_the_credential_out_of_the_k3s_manifest() {
    let (_test_root, output_dir) = k3s_scenario();

    let text = fs::read_to_string(output_dir.join("k3s.yaml")).unwrap();
    let secrets = fs::read_to_string(output_dir.join("secrets.env")).unwrap();
    let password = secrets
        .lines()
        .find_map(|line| line.strip_prefix("ZO_ROOT_USER_PASSWORD="))
        .unwrap();
    assert!(
        !text.contains(password),
        "the scenario credential must never reach a committed manifest",
    );
    assert!(
        text.contains("et-k3s-cluster-secrets"),
        "the Secret is referenced by name",
    );

    // The runners address the hub by its Service, not by the `localhost` the host-networked formats use. Asserted
    // against the builders rather than two literals, so a port change cannot leave the test passing against a URL the
    // generator no longer emits.
    assert!(text.contains(&hub_service_ws_url()));
    assert!(!text.contains(&hub_ws_url()));
}

#[test]
fn regenerate_verification_scans_multiple_verification_subfolders() {
    let test_root = tempdir().unwrap();
    let verification_root = test_root.path().join("verification");
    let local_input_dir = verification_root.join("local/input");
    let ci_input_dir = verification_root.join("ci/input");
    let local_output_dir = verification_root.join("local/output/local-scenario");
    let ci_output_dir = verification_root.join("ci/output/ci-scenario");
    fs::create_dir_all(&local_input_dir).unwrap();
    fs::create_dir_all(&ci_input_dir).unwrap();

    let local_input = local_input_dir.join("local-scenario.yaml");
    let ci_input = ci_input_dir.join("ci-scenario.yaml");

    fs::write(
        &local_input,
        r#"cluster_name: "local-cluster"
deployment_type: "mise"
agents: []
"#,
    )
    .unwrap();
    fs::write(
        &ci_input,
        r#"cluster_name: "ci-cluster"
deployment_type: "mise"
agents: []
"#,
    )
    .unwrap();

    let regenerated = regenerate_verification(&verification_root, None).unwrap();

    assert_eq!(regenerated.len(), 2);
    assert_eq!(regenerated[0].input_file, ci_input);
    assert_eq!(regenerated[0].output_dir, ci_output_dir);
    assert_eq!(regenerated[1].input_file, local_input);
    assert_eq!(regenerated[1].output_dir, local_output_dir);
    assert!(local_output_dir.join("mise.toml").exists());
    assert!(local_output_dir.join("compose.yaml").exists());
    assert!(ci_output_dir.join("mise.toml").exists());
    assert!(ci_output_dir.join("compose.yaml").exists());
}

/// Write a module directory at `dir` declaring `name`, depending on pyodide, with a loader whose source is `loader`.
fn scenario_module(dir: &std::path::Path, name: &str, loader: &str) {
    fs::create_dir_all(dir.join("pkg")).unwrap();
    let package = format!(r#"{{"name": "{name}", "main": "loader.js", "dependencies": {{"pyodide": "*"}}}}"#);
    fs::write(dir.join("pkg/package.json"), package).unwrap();
    fs::write(dir.join("pkg/loader.js"), loader).unwrap();
}

#[test]
fn a_module_paths_entry_holding_no_module_adds_none() {
    // One entry that is not there at all, and a parent whose only other child is a file rather than a module.
    let test_root = tempdir().unwrap();
    scenario_module(&test_root.path().join("parent/module"), "@ext/only", "");
    fs::write(test_root.path().join("parent/notes.txt"), "not a module").unwrap();
    let input_file = test_root.path().join("cluster.yaml");
    let input = "cluster_name: \"external\"\nmodule_paths: [\"absent\", \"parent\"]\n";
    fs::write(&input_file, input).unwrap();

    let _summary = generate_deployment(&input_file, &test_root.path().join("output"), None).unwrap();
    let ws_server_dir = edge_toolkit::config::get_project_root().join("services/ws-server");
    let module_paths = [test_root.path().join("absent"), test_root.path().join("parent")];
    let modules = ["@ext/only".to_string()];
    let scenario = ScenarioModules::new(&ws_server_dir, &modules, false).with_module_paths(&module_paths);
    let paths = scenario_module_paths(&scenario).unwrap();
    // The module, and the pyodide it depends on; nothing from the absent entry or the file.
    // By its components, since a module on another drive than the repository is named by its absolute path.
    assert!(
        paths.iter().any(|path| Path::new(path).ends_with("parent/module")),
        "{paths:?}",
    );
    assert!(
        !paths
            .iter()
            .any(|path| path.contains("absent") || path.contains("notes")),
        "{paths:?}",
    );
}

#[test]
fn module_paths_modules_keep_their_own_identity() {
    let test_root = tempdir().unwrap();
    // Two directories of one name under different parents, which resolution used to fold into one module.
    scenario_module(&test_root.path().join("a/module"), "@ext/a", "");
    scenario_module(&test_root.path().join("b/module"), "@ext/b", "");
    let module_paths = [test_root.path().join("a/module"), test_root.path().join("b/module")];
    let ws_server_dir = edge_toolkit::config::get_project_root().join("services/ws-server");
    let modules = ["@ext/a".to_string(), "@ext/b".to_string()];
    let scenario = ScenarioModules::new(&ws_server_dir, &modules, false).with_module_paths(&module_paths);
    let paths = scenario_module_paths(&scenario).unwrap();

    // By its components, since a module on another drive than the repository is named by its absolute path.
    assert!(
        paths.iter().any(|path| Path::new(path).ends_with("a/module")),
        "{paths:?}",
    );
    assert!(
        paths.iter().any(|path| Path::new(path).ends_with("b/module")),
        "{paths:?}",
    );
}

#[test]
fn a_module_path_that_is_not_plain_is_refused() {
    // Named outright, reported as written, and found under a parent the scenario names, reported where it was found.
    for (module_dir, entry, reported_under_root) in [("c/mod$(id)", "c/mod$(id)", false), ("d/my mod", "d", true)] {
        let test_root = tempdir().unwrap();
        scenario_module(&test_root.path().join(module_dir), "@ext/c", "");
        let input_file = test_root.path().join("cluster.yaml");
        let input = format!("cluster_name: \"external\"\nmodule_paths: [{entry:?}]\n");
        fs::write(&input_file, input).unwrap();

        let refused = generate_deployment(&input_file, &test_root.path().join("output"), None).unwrap_err();
        // Joined a name at a time, as the directory listing it was found by spells it.
        let reported = if reported_under_root {
            module_dir
                .split('/')
                .fold(test_root.path().to_path_buf(), |path, name| path.join(name))
        } else {
            module_dir.into()
        };
        assert_eq!(
            refused.to_string(),
            format!(
                "Module path {reported:?} has a name a shell would interpret or a filesystem would not hold; rename it"
            ),
        );
    }
}

#[test]
fn a_plain_module_path_under_a_directory_a_shell_would_expand_is_refused() {
    // The entry is a plain name, but the scenario sits where it happens to, and that lands in the generated commands.
    let test_root = tempdir().unwrap();
    let scenario_dir = test_root.path().join("case$HOME");
    scenario_module(&scenario_dir.join("modules"), "@ext/c", "");
    let input_file = scenario_dir.join("cluster.yaml");
    fs::write(&input_file, "cluster_name: \"external\"\nmodule_paths: [\"modules\"]\n").unwrap();

    let refused = generate_deployment(&input_file, &test_root.path().join("output"), None).unwrap_err();
    let reported = scenario_dir.join("modules");
    assert_eq!(
        refused.to_string(),
        format!(
            "Module path {reported:?} has a name a shell would interpret or a filesystem would not hold; rename it"
        ),
    );
}

#[test]
fn a_published_hub_serving_module_paths_modules_keeps_the_full_pyodide() {
    let test_root = tempdir().unwrap();
    // The loader shim is what marks a module as needing wheels, which only the full distribution can install.
    scenario_module(
        &test_root.path().join("modules/wheels"),
        "@ext/wheels",
        "await pyodide.loadPackage('micropip'); await micropip.install('x');",
    );
    let input_file = test_root.path().join("cluster.yaml");
    let input = concat!(
        "cluster_name: \"external\"\n",
        "artifact_source: \"published\"\n",
        "module_paths:\n",
        "  - \"modules\"\n",
        "agents:\n",
        "  - name: \"browser\"\n",
        "    resources:\n",
        "      - type: \"wheels\"\n",
    );
    fs::write(&input_file, input).unwrap();
    let output_dir = test_root.path().join("deployment");
    let _summary = generate_deployment(&input_file, &output_dir, None).unwrap();
    let mise_toml = fs::read_to_string(output_dir.join("mise.toml")).unwrap();

    // Setting `MODULES_PATHS` replaces the hub's defaults, which is where the full distribution came from.
    assert!(mise_toml.contains("../modules/wheels"), "{mise_toml}");
    assert!(mise_toml.contains("$(mise where http:pyodide)"), "{mise_toml}");
}

/// Generate a `deployment_type` deployment of a scenario naming one module from its own `module_paths:`.
///
/// The scenario's one entry is the directory `entry`, holding the module `@ext/mine` in its child `module`. Returns the
/// temp root with the output directory inside it, since dropping the root deletes the tree.
fn module_paths_deployment(
    deployment_type: &str,
    entry: &str,
    module: &str,
) -> (tempfile::TempDir, std::path::PathBuf) {
    let test_root = tempdir().unwrap();
    scenario_module(&test_root.path().join(entry).join(module), "@ext/mine", "");
    let input = format!(
        concat!(
            "cluster_name: \"own-modules\"\n",
            "deployment_type: \"{deployment_type}\"\n",
            "module_paths:\n",
            "  - \"{entry}\"\n",
            "agents:\n",
            "  - name: \"browser\"\n",
            "    resources:\n",
            "      - type: \"@ext/mine\"\n",
        ),
        deployment_type = deployment_type,
        entry = entry,
    );
    let input_file = test_root.path().join("cluster.yaml");
    fs::write(&input_file, input).unwrap();
    let output_dir = test_root.path().join("deployment");
    let _summary = generate_deployment(&input_file, &output_dir, None).unwrap();
    (test_root, output_dir)
}

#[test]
fn a_compose_deployment_builds_module_paths_modules_into_its_image() {
    let (_test_root, output_dir) = module_paths_deployment("docker-compose", "modules", "mine");
    let compose = fs::read_to_string(output_dir.join("compose.yaml")).unwrap();
    let dockerfile = fs::read_to_string(output_dir.join("Dockerfile")).unwrap();

    // The entry is handed to the build as its own context, relative to the compose file, and the image copies the
    // module out of it to the path the hub is told to serve.
    assert!(compose.contains("module-path-0: ../modules"), "{compose}");
    assert!(compose.contains("/app/module-paths/0/mine"), "{compose}");
    let copy = r#"COPY --from=module-path-0 --chown=10001:10001 ["mine", "/app/module-paths/0/mine"]"#;
    assert!(dockerfile.contains(copy), "{dockerfile}");
}

#[test]
fn a_k3s_deployment_names_the_module_paths_context_its_image_build_needs() {
    let (_test_root, output_dir) = module_paths_deployment("k3s", "modules", "mine");
    let manifest = fs::read_to_string(output_dir.join("k3s.yaml")).unwrap();
    let readme = fs::read_to_string(output_dir.join("README.md")).unwrap();

    assert!(manifest.contains("/app/module-paths/0/mine"), "{manifest}");
    assert!(readme.contains(" --build-context \"module-path-0="), "{readme}");
}

/// A module directory on a Windows share reads back from the generated `MODULES_PATHS` as itself.
///
/// A scenario kept on a file share and opened by its share path, as Explorer and PowerShell give it, resolves each of
/// its `module_paths:` under `\\server\share`, and a firmware build embeds the module by that full path. Written into
/// the double quotes unescaped, its leading `\\` would read as `\` and name a path that does not exist.
#[test]
fn a_module_path_on_a_windows_share_reads_back_from_modules_paths() {
    let paths = vec![
        "/srv/modules/math1".to_owned(),
        r"\\server\share\scenarios\mine".to_owned(),
    ];
    let mut read = Vec::new();
    for line in wrap_module_paths(&paths).lines() {
        let words = shlex::split(line).unwrap();
        assert_eq!(words.len(), 1);
        let value = words.concat();
        let list = value
            .trim_start_matches("MODULES_PATHS=")
            .trim_start_matches("$MODULES_PATHS, ");
        read.extend(list.split(", ").map(str::to_owned));
    }
    assert_eq!(read, paths);
}
