use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use update_worker::{
    ai::Ai,
    config::Config,
    job::{Job, Status},
    process::Runner,
    source::Source,
    system::System,
    transaction,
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
        for directory in ["flake", "bin", "state", "ai", "old-profile", "new-profile"] {
            fs::create_dir(root.join(directory)).unwrap();
        }
        let config = Config {
            flake_directory: root.join("flake"),
            state_directory: root.join("state"),
            ai_state_directory: root.join("ai"),
            username: nix::unistd::User::from_uid(nix::unistd::geteuid())
                .unwrap()
                .unwrap()
                .name,
            host_name: "test".into(),
            runtime_path: format!(
                "{}:{}",
                root.join("bin").display(),
                std::env::var("PATH").unwrap()
            ),
            manual_inputs: vec!["local".into()],
            local_build_helper: root.join("local-helper"),
            source_state_helper: root.join("verify-helper"),
            deployment_lock: root.join("deployment.lock"),
            active_system: root.join("active"),
            system_profile: root.join("profile"),
            delay_seconds: 259200,
            check_seconds: 86400,
            stale_seconds: 14400,
            notify_interval: 21600,
        };
        let runner = Runner::new(config.runtime_path.as_str());
        let f = Self {
            temp,
            config,
            runner,
        };
        f.git(&["init", "-q", "--template="]);
        fs::write(f.config.flake_directory.join("source"), "committed").unwrap();
        f.write_json(
            "flake/flake.lock",
            &json!({"root":"root","version":7,"nodes":{
                "root":{"inputs":{"nixpkgs":"stable","nixpkgs-unstable":"fast"}},
                "stable":{"locked":{"rev":"a"}},"fast":{"locked":{"rev":"b"}}
            }}),
        );
        f.commit("baseline");
        std::os::unix::fs::symlink(
            f.root().join("old-profile"),
            f.config.ai_state_directory.join("current"),
        )
        .unwrap();
        for program in ["nix", "nix-env", "python3", "notify-send"] {
            f.effect(program, program);
        }
        fs::write(&f.config.deployment_lock, "").unwrap();
        f
    }
    pub fn root(&self) -> &Path {
        self.temp.path()
    }
    pub fn mark(&self, name: &str) {
        fs::write(self.root().join(name), "").unwrap();
    }
    pub fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.root().join(name)).unwrap()
    }
    pub fn profile(&self, name: &str) -> PathBuf {
        fs::canonicalize(self.root().join(name)).unwrap()
    }
    pub fn assert_stage_removed(&self) {
        let stage = self.read("observed-stage");
        assert!(!Path::new(std::str::from_utf8(&stage).unwrap()).exists());
    }
    pub fn json(&self, name: &str) -> Value {
        serde_json::from_slice(&self.read(name)).unwrap()
    }
    pub fn write_json(&self, name: &str, value: &Value) {
        fs::write(self.root().join(name), serde_json::to_vec(value).unwrap()).unwrap();
    }
    pub fn calls(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.root().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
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
    pub fn effect_at(&self, path: &Path, role: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let executable = std::env::current_exe().unwrap();
        let template = executable
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("examples/test-effects");
        assert!(
            template.is_file(),
            "missing Rust fixture: run cargo test, or build --example test-effects before selecting a --test target"
        );
        // Hard links avoid copying the test executable for each fake command.
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
        if fs::hard_link(&template, path).is_err() {
            fs::copy(&template, path).unwrap();
        }
        fs::write(
            path.with_extension("effect.json"),
            serde_json::to_vec(&json!({
                "root": self.root(), "role": role, "python": which("python3")
            }))
            .unwrap(),
        )
        .unwrap();
    }
    pub fn effect(&self, name: &str, role: &str) -> PathBuf {
        let path = self.root().join("bin").join(name);
        self.effect_at(&path, role);
        path
    }
    fn status(&self, job: &Job) -> Status {
        Status::new(self.root().join("status.json"), job).unwrap()
    }
    pub async fn ai(&self, stale: bool) -> anyhow::Result<()> {
        let mut status = self.status(&if stale { Job::AiStale } else { Job::AiUpdate });
        let mut ai = Ai {
            config: &self.config,
            runner: &self.runner,
            status: &mut status,
        };
        if stale {
            ai.stale().await
        } else {
            ai.update().await
        }
    }
    pub fn source(&self) -> Source<'_> {
        Source {
            config: &self.config,
            runner: &self.runner,
        }
    }
    pub fn profiles(&self) {
        for name in ["original", "candidate"] {
            self.effect_at(
                &self.root().join(name).join("bin/switch-to-configuration"),
                &format!("switch-{name}"),
            );
        }
        for link in [&self.config.active_system, &self.config.system_profile] {
            std::os::unix::fs::symlink(self.root().join("original"), link).unwrap();
        }
    }
    pub async fn system() -> Self {
        let f = Self::new();
        f.mark("system-mode");
        f.profiles();
        f.approve().await;
        f
    }
    pub async fn approve(&self) {
        let stage = self.source().stage().await.unwrap();
        let identity = stage.identity().unwrap();
        let lock = stage.lock().unwrap();
        transaction::write_approval(
            &self.config,
            &transaction::approval(
                stage.revision,
                fs::canonicalize(&self.config.active_system).unwrap(),
                &lock,
                identity,
            ),
        )
        .unwrap();
    }
    pub async fn system_job(&self, job: Job) -> anyhow::Result<()> {
        let mut status = self.status(&job);
        System {
            config: &self.config,
            runner: &self.runner,
            status: &mut status,
        }
        .execute(&job)
        .await
        .map(|_| ())
    }
    pub async fn ready(&mut self) {
        self.system_job(Job::Check(false)).await.unwrap();
        self.config.delay_seconds = 0;
        self.system_job(Job::Check(false)).await.unwrap();
        assert!(self.root().join("state/delayed/ready.json").exists());
    }
    pub fn worker(&self, job: &str) -> Command {
        self.write_json("config.json", &serde_json::to_value(&self.config).unwrap());
        let mut command = Command::new(self.effect("worker", "worker"));
        command.arg(job);
        command
    }
}
pub fn which(command: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .unwrap()
        .to_string_lossy()
        .split(':')
        .map(|p| Path::new(p).join(command))
        .find(|p| p.is_file())
}
pub async fn wait_for(path: &Path) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("effect did not reach its synchronization point");
}
