mod dekit;
mod docker_compose;
mod firmware;
mod hub;
mod hub_sharing;
mod k3s;
mod k3s_recovery;
mod mise;
mod process_compose;
mod scenario_image;
mod yaml;

pub use self::dekit::generate_dekit_deployment;
pub(crate) use self::docker_compose::{HUB_IMAGE_BUILD, SCHEDULER_SERVICE, scheduler_service};
pub use self::docker_compose::{docker_image_module_paths, generate_docker_compose_deployment};
pub(crate) use self::firmware::{
    ELSEWHERE_URL as FIRMWARE_ELSEWHERE_URL, FLASH_TASK as FIRMWARE_FLASH_TASK,
    HOST_TEST_TASK as FIRMWARE_HOST_TEST_TASK, flash_task as firmware_flash_task, generate_firmware_deployment,
    validate_devices, validate_firmware,
};
pub(crate) use self::hub::{hub_root_module, serves_a_page};
pub(crate) use self::hub_sharing::{BACKPLANE_TASK, SHARED_STORAGE_TASK, STORAGE_SECRET_ENVS};
pub use self::k3s::generate_k3s_deployment;
pub(crate) use self::k3s::{
    CONTAINERD_TEMPLATE_FILE, CONTAINERD_TEMPLATE_PATH, LB_POOL_LABEL as K3S_LB_POOL_LABEL,
    PLUGIN_NAMESPACE as K3S_PLUGIN_NAMESPACE, needs_containerd_template, plugin_names as k3s_plugin_names,
};
pub(crate) use self::mise::{COLLECTOR_TASK, HUB_TASK, OPENER_TASK, STORAGE_DIR, machine_task};
pub use self::mise::{ScenarioModules, generate_mise_deployment, scenario_module_paths, wrap_module_paths};
pub use self::process_compose::generate_process_compose_deployment;
pub use self::scenario_image::generate_scenario_image;
pub(crate) use self::scenario_image::{ImageNeeds, REGISTRY_TOKEN_ENV, REGISTRY_TOKEN_SECRET, scenario_image_needs};
use self::yaml::document;
