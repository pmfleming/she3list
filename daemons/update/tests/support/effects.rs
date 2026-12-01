//! Rust-only subprocess doubles. Unexpected commands fail closed; nothing
//! falls through to real Nix. Sidecar metadata confines effects to each fixture.
mod metadata;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use update_worker::vendor;

#[derive(Deserialize)]
struct Effect {
    root: PathBuf,
    role: String,
}
impl Effect {
    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    fn has(&self, name: &str) -> bool {
        self.path(name).exists()
    }
    fn mark(&self, name: &str) -> Result<()> {
        Ok(fs::write(self.path(name), "yes")?)
    }
    async fn pause(&self, point: &str) -> Result<()> {
        if self.has(&format!("pause-{point}")) {
            self.mark("started")?;
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
        // Held until the test releases it; default TERM disposition, so a
        // signalled hold never completes its effect.
        if self.has(&format!("hold-{point}")) {
            self.mark("started")?;
            self.marker(&format!("release-{point}")).await?;
        }
        ensure!(
            !self.has(&format!("fail-{point}")),
            "injected {point} failure"
        );
        Ok(())
    }
    async fn marker(&self, name: &str) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !self.has(name) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        Ok(())
    }
    fn log_call(&self, args: &[String]) -> Result<()> {
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("calls"))?;
        Ok(writeln!(log, "{}", serde_json::to_string(args)?)?)
    }
    async fn nix(&self, args: &[String]) -> Result<()> {
        self.log_call(args)?;
        match args.first().map(String::as_str) {
            Some("flake") => match args.get(1).map(String::as_str) {
                Some("update") => self.update_lock(args).await?,
                Some("check") => self.pause("check").await?,
                Some("lock") => {} // No local inputs to resolve in this graph.
                _ => bail!("unexpected flake command: {args:?}"),
            },
            Some("eval") => println!("{{}}"), // Root has no local inputs.
            Some("build") => self.build_system(args).await?,
            _ => bail!("unexpected Nix command: {args:?}"),
        }
        Ok(())
    }
    async fn update_lock(&self, args: &[String]) -> Result<()> {
        self.pause("update").await?;
        let stage = Path::new(
            option(args, "--flake")?
                .strip_prefix("path:")
                .context("expected path flake")?,
        );
        fs::write(
            self.path("observed-stage"),
            stage.as_os_str().as_encoded_bytes(),
        )?;
        fs::copy(stage.join("source"), self.path("observed-source"))?;
        let mut lock: Value = serde_json::from_slice(&fs::read(stage.join("flake.lock"))?)?;
        fs::write(self.path("observed-lock"), serde_json::to_vec(&lock)?)?;
        if self.has("system-mode") {
            let node = if args.get(2).is_some_and(|a| a == "nixpkgs-unstable") {
                "fast"
            } else {
                "stable"
            };
            lock["nodes"][node]["locked"]["rev"] =
                fs::read_to_string(self.path(&format!("{node}-revision")))
                    .unwrap_or_else(|_| format!("new-{node}"))
                    .into();
        }
        fs::write(
            option(args, "--output-lock-file")?,
            serde_json::to_vec(&lock)?,
        )?;
        Ok(())
    }
    async fn vendor_build(&self, args: &[String]) -> Result<()> {
        self.log_call(args)?;
        ensure!(
            !args
                .iter()
                .any(|arg| arg.starts_with("path:") || arg.contains('#')),
            "host flake in vendor build"
        );
        let manifest = args
            .windows(2)
            .find(|p| p[0] == "manifestFile")
            .context("missing manifest")?[1]
            .clone();
        let mut release: Value = serde_json::from_slice(&fs::read(manifest)?)?;
        let tool = release["tool"].as_str().context("missing tool")?.to_owned();
        self.pause(&format!("vendor-{tool}")).await?;
        let out = Path::new(option(args, "--out-link")?);
        let profile = self.path("built").join(
            out.parent()
                .context("generation")?
                .file_name()
                .context("generation name")?,
        );
        fs::create_dir_all(profile.join("share/vendor-ai"))?;
        fs::create_dir_all(profile.join("bin"))?;
        let command = if tool == "antigravity" { "agy" } else { &tool };
        fs::write(profile.join("bin").join(command), "checked tool")?;
        if self.has("wrong-receipt") {
            release["version"] = "0.0.0".into();
        }
        fs::write(
            profile.join("share/vendor-ai/release.json"),
            serde_json::to_vec(&release)?,
        )?;
        replace_link(&profile, out)?;
        if self.has("block-status-after-build") {
            let status = self.path(&format!("ai/vendor/{tool}/status.json"));
            fs::remove_file(&status)?;
            fs::create_dir(status)?;
        }
        if self.has("fail-after-root") {
            bail!("failed after candidate realization");
        }
        Ok(())
    }
    async fn build_system(&self, args: &[String]) -> Result<()> {
        ensure!(
            has(args, "--no-update-lock-file"),
            "build must freeze its lock"
        );
        ensure!(
            self.has("system-mode"),
            "vendor builds must never evaluate a flake"
        );
        self.pause("build").await?;
        if has(args, "--print-out-paths") {
            if self.has("edit-during-verify") {
                fs::write(self.path("flake/source"), "concurrent user edit")?;
            }
            let name = if self.has("wrong-candidate") {
                "original"
            } else {
                "candidate"
            };
            print!(
                "{}",
                fs::read_to_string(self.path("verification-output"))
                    .unwrap_or_else(|_| format!("{}\n", self.path(name).display()))
            );
        }
        if has(args, "--out-link") {
            // Record what an update built: the staged configuration and its lock.
            if let Some(stage) = args.iter().find_map(|a| a.strip_prefix("path:")) {
                let stage = Path::new(stage.split('#').next().unwrap_or_default());
                if stage.join("source").exists() {
                    fs::copy(stage.join("source"), self.path("built-source"))?;
                    fs::copy(stage.join("flake.lock"), self.path("built-lock"))?;
                }
            }
            let link = option(args, "--out-link")?;
            if args.iter().any(|arg| arg.ends_with("#rebuildPreflight")) {
                replace_link(&self.path("preflight"), Path::new(link))?;
                replace_link(&self.path("candidate"), Path::new(&format!("{link}-1")))?;
            } else {
                replace_link(&self.path("candidate"), Path::new(link))?;
            }
        }
        Ok(())
    }
    fn helper(&self, args: &[String]) -> Result<i32> {
        let [operation, rest @ ..] = args else {
            bail!("missing helper arguments");
        };
        match (operation.as_str(), rest) {
            ("preflight", [root]) => {
                let output = Command::new("git")
                    .args(["-C", root, "ls-files", "--others", "--exclude-standard"])
                    .output()?;
                ensure!(
                    output.status.success() && output.stdout.is_empty(),
                    "untracked files in source"
                );
                println!("{}", json!({"repositories":[root]}));
            }
            ("prepare", [input, destination, flag]) => {
                ensure!(!self.has("fail-prepare"), "injected preparation failure");
                ensure!(
                    flag == "--root-is-snapshot" || flag == "--capture-root",
                    "helper must use the captured root"
                );
                let dest = Path::new(destination).join("root");
                fs::create_dir_all(destination)?;
                copy_tree(Path::new(input), &dest)?;
                if self.has("change-helper-source") {
                    fs::write(dest.join("source"), "changed")?;
                }
                let mut result = json!({"flake": format!("path:{}", dest.display())});
                if flag == "--capture-root" {
                    let original = Path::new(destination).join(".approval-root");
                    copy_tree(Path::new(input), &original)?;
                    result["originalRoot"] = json!(original);
                }
                let remote_drift = flag == "--capture-root" && self.has("remote-drift");
                if self.has("local-source") || remote_drift {
                    let path = dest.join("flake.lock");
                    let mut lock: Value = serde_json::from_slice(&fs::read(&path)?)?;
                    if self.has("local-source") {
                        lock["nodes"]["root"]["inputs"]["local"] = "local".into();
                        lock["nodes"]["local"] = json!({"locked": {"path": format!("/nix/store/{}-source", update_worker::fs::hash(&fs::read(self.path("local-source"))?))}});
                    }
                    if remote_drift {
                        lock["nodes"]["stable"]["locked"]["rev"] = "changed".into();
                    }
                    fs::write(path, serde_json::to_vec(&lock)?)?;
                }
                if self.has("wrong-helper-root") {
                    result["flake"] = "path:/wrong".into();
                }
                println!("{result}");
            }
            ("prune-lock", [_, path]) => {
                ensure!(!self.has("fail-prune"), "injected pruning failure");
                let mut lock: Value = serde_json::from_slice(&fs::read(path)?)?;
                if self.has("local-source") {
                    lock["nodes"]["root"]["inputs"]
                        .as_object_mut()
                        .context("inputs")?
                        .remove("local");
                    lock["nodes"]
                        .as_object_mut()
                        .context("nodes")?
                        .remove("local");
                    fs::write(path, serde_json::to_vec(&lock)?)?;
                }
            }
            _ => bail!("unexpected helper command: {args:?}"),
        }
        Ok(0)
    }
    async fn descendants(&self) -> Result<()> {
        let mut term = term_handler()?;
        let _child = Command::new(std::env::current_exe()?)
            .arg("descendant")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.marker("child-ready").await?;
        self.mark("started")?;
        if self.role == "descendants" {
            term.recv().await;
        }
        Ok(())
    }
    async fn run(&self, args: &[String]) -> Result<i32> {
        match self.role.as_str() {
            "nix" => self.nix(args).await?,
            "nix-store" => {
                replace_link(
                    Path::new(option(args, "--realise")?),
                    Path::new(option(args, "--add-root")?),
                )?;
            }
            "nix-env" => {
                self.pause("set-profile").await?;
                replace_link(
                    Path::new(option(args, "--set")?),
                    Path::new(option(args, "--profile")?),
                )?;
            }
            "switch-original" | "switch-candidate" => {
                ensure!(
                    args == ["boot"]
                        || ((self.has("rollback-mode") || self.has("switch-now"))
                            && args == ["switch"]),
                    "must stage boot, never activate the session"
                );
                fs::write(self.path(&format!("{}-mode", self.role)), &args[0])?;
                if self.role == "switch-candidate" {
                    fs::write(self.path("switch-mode"), format!("{}\n", args[0]))?;
                    self.pause("switch").await?;
                } else {
                    self.pause("restore").await?;
                }
                if args == ["switch"] {
                    replace_link(
                        &self.path(if self.role == "switch-candidate" {
                            "candidate"
                        } else {
                            "original"
                        }),
                        &self.path("active"),
                    )?;
                }
                if self.role == "switch-candidate" && self.has("fail-after-switch") {
                    if self.has("edit-lock-after-switch") {
                        fs::write(self.path("flake/flake.lock"), "owner edit")?;
                    }
                    bail!("injected failure after switching the active system");
                }
            }
            "local-build" => return self.helper(args),
            "nix-build" => self.vendor_build(args).await?,
            "hook" => {
                self.mark("executed")?;
                print!("token\0");
            }
            "notify-send" => self.mark("notified")?,
            "exit-error" => return Ok(42),
            "environment" => println!(
                "{}",
                serde_json::to_string(
                    &std::env::vars()
                        // Set by this process's own coverage runtime, not inherited.
                        .filter(|(key, _)| key != "__LLVM_PROFILE_RT_INIT_ONCE")
                        .collect::<std::collections::BTreeMap<_, _>>()
                )?
            ),
            "touch" => self.mark("effect")?,
            "systemctl" => self.log_call(args)?,
            "activation" => {
                self.mark("started")?;
                self.marker("release").await?;
                self.mark("activated")?;
                print!("activated");
            }
            "output" => print!("complete output"),
            "huge-output" => {
                let bytes = vec![b'x'; 1024 * 1024];
                for _ in 0..65 {
                    std::io::stdout().write_all(&bytes)?;
                }
            }
            "graceful" => {
                let mut term = term_handler()?;
                self.mark("started")?;
                term.recv().await;
                self.mark("cleaned")?;
                return Ok(143);
            }
            "descendant" => {
                let _term = term_handler()?; // Catch TERM without exiting.
                self.mark("child-ready")?;
                // The test authorizes effects only after Runner returns.
                self.marker("allow-effect").await?;
                self.mark("escaped")?;
            }
            "descendants" | "orphan" => self.descendants().await?,
            "worker" => {
                let config: update_worker::config::Config =
                    serde_json::from_slice(&fs::read(self.path("config.json"))?)?;
                if args == ["retain-current"] || args == ["recover-deployment"] {
                    return Ok(0);
                }
                if let Some(("admin", command)) = args.split_first().map(|(a, r)| (a.as_str(), r)) {
                    let command: Vec<&str> = command.iter().map(String::as_str).collect();
                    return update_worker::cli::administer_as(&config, &command).await;
                }
                if args == ["host-name"] {
                    println!("{}", config.host_name);
                    return Ok(0);
                }
                if args.first().is_some_and(|s| s == "capture-generation") {
                    return Ok(0);
                }
                if args == ["resolve-packages"] {
                    println!(
                        "{}",
                        serde_json::to_string(&update_worker::package_plan::make(
                            &config,
                            update_worker::job::now()
                        )?)?
                    );
                    return Ok(0);
                }
                if let [operation, path] = args
                    && operation == "verify-package-plan"
                {
                    let plan = serde_json::from_slice(&fs::read(path)?)?;
                    update_worker::package_plan::verify(&config, &plan, update_worker::job::now())?;
                    return Ok(0);
                }
                if args.first().is_some_and(|s| s == "source") {
                    println!(
                        "{}",
                        update_worker::manifest::command(&config, &args[1..]).await?
                    );
                    return Ok(0);
                }
                let job = if args.first().is_some_and(|s| s == "ai-tools") {
                    let operation = update_worker::vendor::Operation::parse(&args[1..])?;
                    match operation {
                        update_worker::vendor::Operation::Status(_) => {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&update_worker::vendor::reports(
                                    &config
                                ))?
                            );
                            return Ok(0);
                        }
                        update_worker::vendor::Operation::Rollback(_)
                        | update_worker::vendor::Operation::Resume(_) => {
                            update_worker::vendor::control(&config, &operation)?;
                            return Ok(0);
                        }
                        _ => update_worker::job::Job::Vendor(operation),
                    }
                } else {
                    update_worker::job::Job::parse(args)?
                };
                if self.has("metadata.json") {
                    let client: metadata::Metadata =
                        serde_json::from_slice(&fs::read(self.path("metadata.json"))?)?;
                    return update_worker::worker::execute_with_metadata(
                        &config,
                        job,
                        Some(&client),
                    )
                    .await;
                }
                return update_worker::worker::execute(&config, job).await;
            }
            role => bail!("unexpected effect role: {role}"),
        }
        Ok(0)
    }
}
fn term_handler() -> std::io::Result<tokio::signal::unix::Signal> {
    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
}
fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}
fn option<'a>(args: &'a [String], name: &str) -> Result<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].as_str())
        .with_context(|| format!("missing {name}: {args:?}"))
}
fn replace_link(target: &Path, link: &Path) -> Result<()> {
    let temp = link.with_extension("new-link");
    std::os::unix::fs::symlink(target, &temp)?;
    Ok(fs::rename(temp, link)?)
}
// Deliberately independent of production snapshot copying: a defect there must
// not make both sides of the helper identity check agree on an incorrect tree.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, dest)?;
        } else if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}
async fn run() -> Result<i32> {
    let executable = std::env::current_exe()?;
    let role = executable.with_extension("effect.json");
    // Cargo runs the unconfigured `--all-targets` build itself; it is not an effect.
    if !role.exists()
        && executable
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("test_effects-"))
    {
        return Ok(0);
    }
    let mut effect: Effect = serde_json::from_slice(&fs::read(role)?)?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "descendant") {
        effect.role = "descendant".into();
    }
    effect.run(&args).await
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    match run().await {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("test effect: {error:#}");
            std::process::exit(1);
        }
    }
}
