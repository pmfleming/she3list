//! Private test configuration; runtime commands remain disabled until a fixture opts in.
use crate::{config::Config, vendor::VendorConfig};
use std::path::Path;

pub fn config(root: &Path) -> Config {
    Config {
        package_registry: Default::default(),
        flake_directory: root.join("flake"),
        state_directory: root.join("state"),
        ai_state_directory: root.join("ai"),
        username: nix::unistd::User::from_uid(nix::unistd::geteuid())
            .unwrap()
            .unwrap()
            .name,
        host_name: "test".into(),
        runtime_path: "/nonexistent".into(),
        manual_inputs: vec!["local".into()],
        local_build_helper: root.join("local-helper"),
        vendor: VendorConfig {
            nixpkgs: root.join("packaging-nixpkgs"),
            recipe: root.join("recipe.nix"),
            extensions: root.join("extensions"),
            ca_bundle: root.join("ca.pem"),
            bootstrap: Default::default(),
        },
        deployment_lock: root.join("deployment.lock"),
        active_system: root.join("active"),
        booted_system: root.join("booted"),
        system_profile: root.join("profile"),
        delay_seconds: 259200,
        check_seconds: 86400,
        stale_seconds: 14400,
        notify_interval: 21600,
        notification_owner: Default::default(),
        // Nothing of the computer that runs the tests.
        system_bus: Some("unix:path=/nonexistent".into()),
    }
}
