#![allow(dead_code)]
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use update_worker::{
    config::Config,
    job::{Job, Status},
    process::Runner,
};
pub struct Fixture {
    pub temp: tempfile::TempDir,
    pub config: Config,
    pub runner: Runner,
}
impl Fixture {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let flake = root.join("flake");
        fs::create_dir(&flake).unwrap();
        let bin = root.join("bin");
        fs::create_dir(&bin).unwrap();
        for directory in ["state", "ai", "old-profile", "new-profile"] {
            fs::create_dir(root.join(directory)).unwrap();
        }
        let config = Config {
            flake_directory: flake,
            state_directory: root.join("state"),
            ai_state_directory: root.join("ai"),
            username: nix::unistd::User::from_uid(nix::unistd::geteuid())
                .unwrap()
                .unwrap()
                .name,
            host_name: "test".into(),
            runtime_path: format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            manual_inputs: vec!["local".into()],
            local_build_helper: root.join("local.py"),
            source_state_helper: root.join("verify.py"),
            deployment_lock: root.join("deployment.lock"),
            active_system: root.join("active"),
            system_profile: root.join("profile"),
            delay_seconds: 259200,
            check_seconds: 86400,
            stale_seconds: 14400,
            notify_interval: 21600,
        };
        let runner = Runner::new(config.runtime_path.clone());
        let f = Self {
            temp,
            config,
            runner,
        };
        f.git(&["init", "-q", "--template="]);
        fs::write(f.config.flake_directory.join("source"), "committed").unwrap();
        fs::write(f.config.flake_directory.join("flake.lock"), r#"{"root":"root","version":7,"nodes":{"root":{"inputs":{"nixpkgs":"stable","nixpkgs-unstable":"fast"}},"stable":{"locked":{"rev":"a"}},"fast":{"locked":{"rev":"b"}}}}"#).unwrap();
        f.commit("baseline");
        std::os::unix::fs::symlink(
            f.root().join("old-profile"),
            f.config.ai_state_directory.join("current"),
        )
        .unwrap();
        f
    }
    pub fn root(&self) -> &Path {
        self.temp.path()
    }
    pub fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-C",
            ])
            .arg(&self.config.flake_directory)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().into()
    }
    pub fn commit(&self, message: &str) {
        self.git(&["add", "."]);
        self.git(&["commit", "-qm", message]);
    }
    pub fn executable(&self, name: &str, body: &str) -> PathBuf {
        let path = self.root().join("bin").join(name);
        fs::write(&path, format!("#!{}\n{}", which("sh").display(), body)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
    pub fn status(&self, job: Job) -> Status {
        Status::new(self.root().join("status.json"), &job).unwrap()
    }
    pub fn fake_nix(&self) {
        self.executable("nix", &format!(r#"
set -eu
root='{}'
printf '%s\n' "$*" >> "$root/calls"
case "$1 $2" in
 'flake update')
   shift 2
   while [ "$#" -gt 0 ]; do case "$1" in --flake) shift; stage=${{1#path:}};; --output-lock-file) shift; out=$1;; esac; shift; done
   cp "$stage/flake.lock" "$out"
   cp "$stage/source" "$root/observed-source"
   ;;
 'build --no-link') test ! -f "$root/fail-extensions";;
 'build --no-update-lock-file')
   test ! -f "$root/fail-profile"
   rm -f "$root/ai/current"
   ln -s "$root/new-profile" "$root/ai/current"
   ;;
 *) exit 50;;
esac
"#, self.root().display()));
    }
}
pub fn which(command: &str) -> PathBuf {
    std::env::var_os("PATH")
        .unwrap()
        .to_string_lossy()
        .split(':')
        .map(|p| Path::new(p).join(command))
        .find(|p| p.is_file())
        .unwrap()
}
