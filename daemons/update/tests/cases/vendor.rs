use crate::{
    common::{Fixture, cli, strings, terminate, wait_for},
    metadata::Metadata,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};
use update_api::params::{Pin, PolicyChange};
use update_worker::{
    fs::{hash, lock},
    job::Job,
    vendor::{
        self, Comparison, Operation, Tool, ToolPhase, Version, command, discovery,
        profiles::Profiles,
    },
    worker,
};

const PI_INTEGRITY: &str = "sha512-FR+9HzdrqtYBUQJz4FkL50fN2Qs42/74SEcuf5EPM30fl+vR9BKarSYL9GE1ExEITJiG9Dmb1hjiNq5N+lUv3g==";

struct Harness {
    f: Fixture,
    metadata: Metadata,
}
impl Harness {
    fn new() -> Self {
        let mut h = Self {
            f: Fixture::new(),
            metadata: Metadata::default(),
        };
        fs::create_dir(h.f.root().join("old-profile/bin")).unwrap();
        for tool in Tool::ALL {
            fs::write(
                h.f.root().join("old-profile/bin").join(command(tool)),
                "bootstrap",
            )
            .unwrap();
            h.publish(tool, "1.2.3");
        }
        h
    }
    async fn pending_upgrade() -> (Self, Option<PathBuf>) {
        let mut h = Self::new();
        assert_eq!(h.run(&[Tool::Claude], false).await, 0);
        let current = h.pointer("current");
        assert!(current.is_some());
        h.publish(Tool::Claude, "1.2.4");
        (h, current)
    }
    // Inspect links independently of the profile manager being tested.
    fn pointer(&self, name: &str) -> Option<PathBuf> {
        match fs::read_link(self.f.root().join("ai/vendor/claude").join(name)) {
            Ok(path) => Some(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("read {name} pointer: {error}"),
        }
    }
    fn profiles(&self) -> Profiles<'_> {
        Profiles {
            config: &self.f.config,
            runner: &self.f.runner,
        }
    }
    fn put(&mut self, url: &str, value: Value) {
        self.metadata
            .responses
            .insert(url.into(), serde_json::to_vec(&value).unwrap());
    }
    fn publish(&mut self, tool: Tool, version: &str) {
        if tool == Tool::Claude {
            self.metadata.responses.insert(
                "https://downloads.claude.ai/claude-code-releases/latest".into(),
                version.as_bytes().to_vec(),
            );
            self.put(
                &format!(
                    "https://downloads.claude.ai/claude-code-releases/{version}/manifest.json"
                ),
                json!({"version":version,"platforms":{"linux-x64":{"checksum":"a".repeat(64)}}}),
            );
            return;
        }
        if tool == Tool::Antigravity {
            self.put(
                &latest(tool),
                json!({"version":version,
                    "url":format!("https://storage.googleapis.com/antigravity-public/antigravity-cli/{version}-123456/linux-x64/cli_linux_x64.tar.gz"),
                    "sha512":format!("{:x}", Sha512::digest(b"archive"))}),
            );
            return;
        }
        let repo = repo(tool);
        let tag = format!(
            "{}{version}",
            if tool == Tool::Codex { "rust-v" } else { "v" }
        );
        let mut files = BTreeMap::new();
        match tool {
            Tool::Codex => {
                files.insert(
                    "codex-package-x86_64-unknown-linux-musl.tar.gz".into(),
                    b"archive".to_vec(),
                );
            }
            Tool::T3 => {
                files.insert(
                    format!("t3-{version}-linux-x64.tar.gz"),
                    b"archive".to_vec(),
                );
                files.insert(format!("T3-Code-{version}-amd64.deb"), b"desktop".to_vec());
            }
            Tool::Pi => {
                files.insert(
                    "pi-coding-agent-install-package.json".into(),
                    serde_json::to_vec(
                        &json!({"dependencies":{"@earendil-works/pi-coding-agent":version}}),
                    )
                    .unwrap(),
                );
                files.insert("pi-coding-agent-install-package-lock.json".into(), serde_json::to_vec(&json!({"packages":{"":{},"node_modules/@earendil-works/pi-coding-agent":{"version":version,"resolved":format!("https://registry.npmjs.org/@earendil-works/pi-coding-agent/-/{version}.tgz")}}})).unwrap());
                self.put(&format!("https://registry.npmjs.org/@earendil-works/pi-coding-agent/{version}"), json!({"dist":{"tarball":format!("https://registry.npmjs.org/@earendil-works/pi-coding-agent/-/{version}.tgz"),"integrity":PI_INTEGRITY}}));
            }
            Tool::Claude | Tool::Antigravity => unreachable!(),
        }
        self.github_files(tool, repo, &tag, files);
    }
    fn github_files(
        &mut self,
        tool: Tool,
        repo: &str,
        tag: &str,
        mut files: BTreeMap<String, Vec<u8>>,
    ) {
        let sums = files
            .iter()
            .map(|(name, bytes)| format!("{}  {name}\n", hash(bytes)))
            .collect::<String>();
        files.insert(
            if tool == Tool::Codex {
                "codex-package_SHA256SUMS"
            } else {
                "SHA256SUMS"
            }
            .into(),
            sums.into_bytes(),
        );
        let assets: Vec<_> = files.into_iter().map(|(name, bytes)| {
            let url = format!("https://github.com/{repo}/releases/download/{tag}/{name}");
            let asset = json!({"name":name,"browser_download_url":url,"digest":format!("sha256:{}",hash(&bytes))});
            self.metadata.responses.insert(url, bytes);
            asset
        }).collect();
        self.put(&latest(tool), json!({"draft":false,"prerelease":false,"tag_name":tag,"assets":assets,"html_url":format!("https://github.com/{repo}/releases/tag/{tag}"),"published_at":"2026-10-08T00:00:00Z"}));
    }
    async fn run(&self, tools: &[Tool], check: bool) -> i32 {
        worker::execute_with_metadata(
            &self.f.config,
            Job::Vendor(Operation::Update(tools.to_vec(), check)),
            Some(&self.metadata),
        )
        .await
        .unwrap()
    }
    fn job(&self) -> Value {
        self.f.json("state/jobs/ai-tools.json")
    }
    fn calls(&self) -> usize {
        self.f.calls().len()
    }
    fn state(&self, tool: Tool) -> vendor::ToolState {
        self.profiles().report(tool)
    }
    fn installed(&self, tool: Tool) -> Option<String> {
        self.state(tool).installed_version
    }
    fn mutate_release(&mut self, tool: Tool, f: impl FnOnce(&mut Value)) {
        let url = latest(tool);
        let mut release: Value = serde_json::from_slice(&self.metadata.responses[&url]).unwrap();
        f(&mut release);
        self.put(&url, release);
    }
}
#[tokio::test]
async fn reported_freshness_compares_versions_receipts_and_packaging_without_mutation() {
    let mut h = Harness::new();
    assert!(h.state(Tool::Claude).comparison.is_none());
    assert_eq!(h.run(&[Tool::Claude], false).await, 0);
    assert_eq!(h.state(Tool::Claude).comparison, Some(Comparison::Current));
    let status = h.f.read("ai/vendor/claude/status.json");
    let calls = h.calls();
    h.state(Tool::Claude);
    assert_eq!(h.f.read("ai/vendor/claude/status.json"), status);
    assert_eq!(h.calls(), calls);
    h.publish(Tool::Claude, "1.2.4");
    assert_eq!(h.run(&[Tool::Claude], true).await, 0);
    assert_eq!(h.state(Tool::Claude).comparison, Some(Comparison::Newer));
    // Neither a forged cached comparison nor a hold changes release evidence.
    let mut saved = h.f.json("ai/vendor/claude/status.json");
    saved["comparison"] = json!("current");
    h.f.write_json("ai/vendor/claude/status.json", &saved);
    h.f.write_json(
        "ai/vendor/claude/hold.json",
        &json!({"since":1,"reason":"rollback"}),
    );
    assert_eq!(h.state(Tool::Claude).comparison, Some(Comparison::Newer));
    assert!(h.state(Tool::Claude).hold.is_some());
    fs::remove_file(h.f.root().join("ai/vendor/claude/hold.json")).unwrap();
    h.publish(Tool::Claude, "1.2.3");
    assert_eq!(h.run(&[Tool::Claude], true).await, 0);
    h.f.config.vendor.recipe = h.f.root().join("different-recipe.nix");
    assert_eq!(h.state(Tool::Claude).comparison, Some(Comparison::Rebuild));
    h.publish(Tool::Claude, "1.2.2");
    assert_eq!(h.run(&[Tool::Claude], true).await, 1);
    assert_eq!(h.state(Tool::Claude).comparison, Some(Comparison::Ahead));
}

fn repo(tool: Tool) -> &'static str {
    match tool {
        Tool::Codex => "openai/codex",
        Tool::Pi => "earendil-works/pi",
        Tool::T3 => "pingdotgg/t3code",
        Tool::Claude | Tool::Antigravity => unreachable!(),
    }
}
fn latest(tool: Tool) -> String {
    if tool == Tool::Antigravity {
        return "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json".into();
    }
    format!(
        "https://api.github.com/repos/{}/releases/latest",
        repo(tool)
    )
}

#[tokio::test]
async fn official_release_discovery_and_exact_pi_integrity_completion() {
    let h = Harness::new();
    for tool in Tool::ALL {
        let release = discovery::discover(&h.metadata, tool).await.unwrap();
        assert_eq!(release.tool, tool);
        assert_eq!(release.version, "1.2.3");
        if tool == Tool::Pi {
            assert_eq!(
                release.npm_integrities.unwrap()["node_modules/@earendil-works/pi-coding-agent"],
                PI_INTEGRITY
            );
        }
    }
    assert!(
        h.metadata
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|url| url.ends_with("pi-coding-agent/1.2.3"))
    );
}
#[tokio::test]
async fn antigravity_requires_a_stable_version_and_hashed_official_archive() {
    let h = Harness::new();
    let release = discovery::discover(&h.metadata, Tool::Antigravity)
        .await
        .unwrap();
    assert_eq!(release.assets.len(), 1);
    assert_eq!(
        release.assets["archive"].url,
        "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.2.3-123456/linux-x64/cli_linux_x64.tar.gz"
    );
    assert!(release.assets["archive"].hash.starts_with("sha512-"));
    discovery::verify(b"archive", &release.assets["archive"]).unwrap();
    assert!(discovery::verify(b"tampered", &release.assets["archive"]).is_err());
    assert_eq!(
        *h.metadata.requests.lock().unwrap(),
        vec![latest(Tool::Antigravity)]
    );
    for mode in [
        "prerelease",
        "version",
        "url",
        "platform",
        "build",
        "query",
        "digest",
        "short",
        "unicode",
        "missing",
    ] {
        let mut h = Harness::new();
        h.mutate_release(Tool::Antigravity, |r| match mode {
            "prerelease" => r["version"] = "1.2.3-preview.1".into(),
            "version" => r["version"] = "1.2.4".into(),
            "url" => r["url"] = "https://evil.invalid/archive.tar.gz".into(),
            "platform" => {
                r["url"] = r["url"]
                    .as_str()
                    .unwrap()
                    .replace("linux-x64", "linux-arm")
                    .into()
            }
            "build" => {
                r["url"] = r["url"]
                    .as_str()
                    .unwrap()
                    .replace("123456", "../123456")
                    .into()
            }
            "query" => r["url"] = format!("{}?redirect=1", r["url"].as_str().unwrap()).into(),
            "digest" => r["sha512"] = "g".repeat(128).into(),
            "short" => r["sha512"] = "a".repeat(64).into(),
            "unicode" => r["sha512"] = "é".repeat(64).into(),
            "missing" => r["sha512"] = Value::Null,
            _ => unreachable!(),
        });
        assert!(
            discovery::discover(&h.metadata, Tool::Antigravity)
                .await
                .is_err(),
            "{mode}"
        );
    }
}

#[test]
fn stable_versions_and_vendor_checksums_are_strict() {
    for version in [
        "v1.2.3",
        "1.2",
        "1.2.3-rc.1",
        "1.2.3+build",
        "1.2.3.4",
        "-1.2.3",
        "١.2.3",
        "",
        ".2.3",
        "1..3",
        "1.2.",
        "+1.2.3",
        " 1.2.3",
        "18446744073709551616.0.0",
        "0.18446744073709551616.0",
        "0.0.18446744073709551616",
    ] {
        assert!(version.parse::<Version>().is_err(), "{version}");
    }
    assert!("1.10.0".parse::<Version>().unwrap() > "1.9.99".parse::<Version>().unwrap());
    assert_eq!(
        discovery::sha256(&"0".repeat(64)).unwrap(),
        "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
    );
    for hash in ["", "sha256:abc", &"g".repeat(64), &"a".repeat(63)] {
        assert!(discovery::sha256(hash).is_err());
    }
}
#[tokio::test]
async fn github_metadata_fails_closed_on_tag_url_digest_and_prerelease_errors() {
    for mode in [
        "draft",
        "prerelease",
        "tag",
        "url",
        "digest",
        "conflict",
        "sums-corrupt",
        "duplicate",
        "duplicate-archive",
        "missing",
        "missing-sums",
    ] {
        let mut h = Harness::new();
        h.mutate_release(Tool::Codex, |r| match mode {
            "draft" | "prerelease" => r[mode] = true.into(),
            "tag" => r["tag_name"] = "v1.2.3".into(),
            "url" => r["assets"][0]["browser_download_url"] = "https://evil.invalid/archive".into(),
            "digest" => r["assets"][0]["digest"] = Value::Null,
            "conflict" => {
                let assets = r["assets"].as_array_mut().unwrap();
                let a = assets
                    .iter_mut()
                    .find(|a| a["name"].as_str().unwrap().ends_with("tar.gz"))
                    .unwrap();
                a["digest"] = format!("sha256:{}", "a".repeat(64)).into();
            }
            "duplicate" | "duplicate-archive" => {
                let assets = r["assets"].as_array_mut().unwrap();
                let suffix = if mode == "duplicate" {
                    "SHA256SUMS"
                } else {
                    "tar.gz"
                };
                let entry = assets
                    .iter()
                    .find(|asset| asset["name"].as_str().unwrap().ends_with(suffix))
                    .unwrap()
                    .clone();
                assets.push(entry);
            }
            "missing" | "missing-sums" => {
                r["assets"].as_array_mut().unwrap().retain(|asset| {
                    asset["name"].as_str().unwrap().ends_with("tar.gz") == (mode == "missing-sums")
                });
            }
            _ => {}
        });
        if mode == "sums-corrupt" {
            h.metadata.responses.insert("https://github.com/openai/codex/releases/download/rust-v1.2.3/codex-package_SHA256SUMS".into(), b"tampered".to_vec());
        }
        assert!(
            discovery::discover(&h.metadata, Tool::Codex).await.is_err(),
            "{mode}"
        );
    }
}
#[tokio::test]
async fn claude_rejects_mismatched_versions_and_missing_checksums() {
    for mode in ["version", "checksum"] {
        let mut h = Harness::new();
        let url = "https://downloads.claude.ai/claude-code-releases/1.2.3/manifest.json";
        let mut value: Value = serde_json::from_slice(&h.metadata.responses[url]).unwrap();
        if mode == "version" {
            value["version"] = "1.2.4".into();
        } else {
            value["platforms"]["linux-x64"]["checksum"] = Value::Null;
        }
        h.put(url, value);
        assert!(
            discovery::discover(&h.metadata, Tool::Claude)
                .await
                .is_err()
        );
    }
}
#[tokio::test]
async fn pi_hashed_installer_still_requires_registry_only_pinned_dependencies() {
    for mode in [
        "package-version",
        "lock-version",
        "file",
        "git",
        "link",
        "link-type",
        "integrity-type",
        "integrity",
        "truncated",
        "tarball",
        "existing",
    ] {
        let mut h = Harness::new();
        let base = "https://github.com/earendil-works/pi/releases/download/v1.2.3/";
        let names = [
            "pi-coding-agent-install-package.json",
            "pi-coding-agent-install-package-lock.json",
        ];
        let mut files: BTreeMap<String, Vec<u8>> = names
            .into_iter()
            .map(|name| {
                (
                    name.into(),
                    h.metadata.responses[&format!("{base}{name}")].clone(),
                )
            })
            .collect();
        let mut package: Value = serde_json::from_slice(&files[names[0]]).unwrap();
        let mut lock: Value = serde_json::from_slice(&files[names[1]]).unwrap();
        let entry = &mut lock["packages"]["node_modules/@earendil-works/pi-coding-agent"];
        match mode {
            "package-version" => {
                package["dependencies"]["@earendil-works/pi-coding-agent"] = "9.9.9".into()
            }
            "lock-version" => entry["version"] = "9.9.9".into(),
            "file" => entry["resolved"] = "file:/tmp/evil".into(),
            "git" => entry["resolved"] = "git+https://github.com/evil/evil".into(),
            "link" => entry["link"] = true.into(),
            "link-type" => entry["link"] = "true".into(),
            "integrity-type" => entry["integrity"] = 42.into(),
            "integrity" => entry["integrity"] = "sha512-unpinned!".into(),
            "truncated" => entry["integrity"] = "sha512-YQ==".into(),
            "existing" => entry["integrity"] = PI_INTEGRITY.into(),
            _ => {}
        }
        files.insert(names[0].into(), serde_json::to_vec(&package).unwrap());
        files.insert(names[1].into(), serde_json::to_vec(&lock).unwrap());
        h.github_files(Tool::Pi, repo(Tool::Pi), "v1.2.3", files);
        if mode == "tarball" {
            h.put("https://registry.npmjs.org/@earendil-works/pi-coding-agent/1.2.3", json!({"dist":{"tarball":"https://registry.npmjs.org/other.tgz","integrity":PI_INTEGRITY}}));
        }
        let result = discovery::discover(&h.metadata, Tool::Pi).await;
        if mode == "existing" {
            assert!(result.unwrap().npm_integrities.unwrap().is_empty());
            assert!(
                !h.metadata
                    .requests
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|url| url.starts_with("https://registry.npmjs.org/"))
            );
        } else {
            assert!(result.is_err(), "{mode}");
        }
    }
}
#[tokio::test]
async fn registry_integrities_require_complete_base64_digests() {
    let sha256 = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    for (integrity, valid) in [
        (sha256.to_owned(), true),
        (PI_INTEGRITY.to_owned(), true),
        (sha256.trim_end_matches('=').to_owned(), true),
        (PI_INTEGRITY.trim_end_matches('=').to_owned(), true),
        ("sha512-YQ==".into(), false),
        (sha256.replacen("sha256", "sha512", 1), false),
        (format!("{sha256}="), false),
        (sha256.replace("AAA=", "AAB="), false),
        ("sha256-".into(), false),
        (sha256.replacen("sha256", "sha1", 1), false),
    ] {
        let mut h = Harness::new();
        h.put(
            "https://registry.npmjs.org/@earendil-works/pi-coding-agent/1.2.3",
            json!({"dist":{
                "tarball":"https://registry.npmjs.org/@earendil-works/pi-coding-agent/-/1.2.3.tgz",
                "integrity":integrity,
            }}),
        );
        assert_eq!(
            discovery::discover(&h.metadata, Tool::Pi).await.is_ok(),
            valid,
            "{integrity}"
        );
    }
}

#[tokio::test]
async fn activation_failure_isolation_and_no_host_worktree_dependency() {
    let h = Harness::new();
    fs::write(h.f.root().join("flake/untracked"), "unrelated").unwrap();
    fs::remove_dir_all(h.f.root().join("flake/.git")).unwrap();
    h.f.mark("fail-vendor-pi");
    assert_eq!(h.run(&Tool::ALL, false).await, 1);
    for tool in [Tool::Claude, Tool::Codex, Tool::Antigravity, Tool::T3] {
        assert_eq!(h.installed(tool).as_deref(), Some("1.2.3"));
    }
    assert_eq!(h.state(Tool::Pi).origin, "bootstrap");
    assert_eq!(h.calls(), Tool::ALL.len());
    assert_eq!(h.job()["phase"], "blocked");
    let database =
        h.f.root()
            .join("state")
            .join(shelllist_update_store::FILE_NAME);
    let runs = shelllist_update_store::public::history(&database).unwrap();
    let run = runs.unwrap().remove(0);
    assert_eq!(h.job()["id"], run.job.id.as_str());
    assert_eq!(run.components.len(), Tool::ALL.len());
    for (component, tool) in run.components.iter().zip(Tool::ALL) {
        assert_eq!(component.name, tool.name());
        assert!(component.before.is_none());
        assert_eq!(
            component.after.as_deref(),
            (tool != Tool::Pi).then_some("1.2.3")
        );
        assert_eq!(component.changed, tool != Tool::Pi);
    }
    assert_eq!(h.f.profile("ai/current"), h.f.root().join("old-profile"));
}

#[tokio::test]
async fn checks_refresh_freshness_not_activation_and_no_automatic_downgrades() {
    let (mut h, installed) = Harness::pending_upgrade().await;
    // A successful targeted update must not hide unrelated aggregate health problems.
    assert_eq!(h.job()["status"], "failed");
    assert_eq!(h.job()["exit_code"], 1);
    assert!(
        h.job()["error"]
            .as_str()
            .unwrap()
            .contains("no successful release check")
    );
    assert_eq!(h.run(&[Tool::Claude], true).await, 0);
    assert_eq!(h.pointer("current"), installed);
    let state = h.state(Tool::Claude);
    assert_eq!(state.phase, ToolPhase::Available);
    assert!(state.finished_at.is_some());
    assert!(!state.stale);
    h.publish(Tool::Claude, "1.2.2");
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    assert_eq!(h.pointer("current"), installed);
    assert!(h.state(Tool::Claude).error.unwrap().contains("downgrade"));
}
#[tokio::test]
async fn rollback_holds_before_publication_and_resume_is_explicit() {
    let (h, first) = Harness::pending_upgrade().await;
    h.run(&[Tool::Claude], false).await;
    vendor::control(&h.f.config, &Operation::Rollback(Tool::Claude)).unwrap();
    assert_eq!(h.pointer("current"), first);
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    let state = h.state(Tool::Claude);
    assert_eq!(state.phase, ToolPhase::Held);
    assert!(state.finished_at.is_some());
    vendor::control(&h.f.config, &Operation::Resume(Tool::Claude)).unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 0);
    assert_eq!(h.installed(Tool::Claude).as_deref(), Some("1.2.4"));
}
#[tokio::test]
async fn failed_build_or_receipt_preserves_current_and_removes_candidate_root() {
    for failure in ["fail-vendor-claude", "wrong-receipt", "fail-after-root"] {
        let (h, installed) = Harness::pending_upgrade().await;
        h.f.mark(failure);
        assert_eq!(h.run(&[Tool::Claude], false).await, 1, "{failure}");
        assert_eq!(h.pointer("current"), installed);
        assert_eq!(
            fs::read_dir(h.profiles().directory(Tool::Claude).join("generations"))
                .unwrap()
                .count(),
            1
        );
    }
}
#[tokio::test]
async fn failed_inputs_are_suppressed_until_retry_or_changed_recipe() {
    let mut h = Harness::new();
    h.f.mark("fail-vendor-claude");
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    let calls = h.calls();
    assert!(h.state(Tool::Claude).build_failure.is_some());
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    assert_eq!(h.run(&[Tool::Claude], true).await, 1);
    assert_eq!(h.calls(), calls);
    assert_eq!(h.state(Tool::Claude).phase, ToolPhase::Failed);
    let mut expired = h.state(Tool::Claude);
    expired.build_failure.as_mut().unwrap().retry_at = Some(1);
    h.profiles().save(&expired).unwrap();
    assert_eq!(h.run(&[Tool::Claude], true).await, 1);
    assert_eq!(h.state(Tool::Claude).phase, ToolPhase::Failed);
    assert_eq!(
        h.calls(),
        calls,
        "check-only must neither retry nor hide an overdue failure"
    );
    h.f.config.vendor.recipe = h.f.root().join("new-recipe.nix");
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    assert_eq!(h.calls(), calls + 1);
    vendor::control(&h.f.config, &Operation::Retry(Tool::Claude)).unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    assert_eq!(h.calls(), calls + 2);
    h.publish(Tool::Claude, "1.2.4");
    fs::remove_file(h.f.root().join("fail-vendor-claude")).unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 0);
    assert!(h.state(Tool::Claude).build_failure.is_none());
    vendor::control(&h.f.config, &Operation::Rollback(Tool::Claude)).unwrap();
    assert!(vendor::control(&h.f.config, &Operation::Retry(Tool::Claude)).is_err());
}

#[tokio::test]
async fn build_deadlines_back_off_but_user_cancellation_does_not() {
    use std::sync::atomic::Ordering;
    use update_worker::job::Status;

    for mode in ["command-timeout", "job-timeout", "cancelled"] {
        let mut h = Harness::new();
        h.f.mark("pause-vendor-claude");
        h.f.runner.grace = Duration::from_millis(20);
        h.f.runner.timeout = Duration::from_millis(500);
        let mut status = Status::new(
            h.f.root().join("status.json"),
            &Job::Vendor(Operation::Update(vec![Tool::Claude], false)),
        )
        .unwrap();
        let stop = async {
            wait_for(&h.f.root().join("started")).await;
            match mode {
                "job-timeout" => h.f.runner.timed_out.store(true, Ordering::SeqCst),
                "cancelled" => h.f.runner.cancelled.store(true, Ordering::SeqCst),
                _ => {}
            }
        };
        let operation = Operation::Update(vec![Tool::Claude], false);
        let (_, outcome) = tokio::join!(
            stop,
            vendor::batch(
                &h.f.config,
                &h.f.runner,
                &mut status,
                &operation,
                Some(&h.metadata)
            )
        );
        assert_eq!(outcome.unwrap().exit_code, 1);
        let state = h.state(Tool::Claude);
        if mode == "cancelled" {
            assert!(state.build_failure.is_none());
        } else {
            let failure = state.build_failure.unwrap();
            assert!(!failure.deterministic);
            assert!(failure.retry_at.unwrap() > failure.last_failed_at);
            assert!(failure.error.contains("timed out"));
            let calls = h.calls();
            assert_eq!(h.run(&[Tool::Claude], false).await, 1);
            assert_eq!(h.calls(), calls, "deadline failure was retried immediately");
        }
        assert!(h.profiles().installed(Tool::Claude).unwrap().is_none());
    }
}

#[tokio::test]
async fn retention_removes_abandoned_candidates_but_keeps_current_and_previous() {
    let mut h = Harness::new();
    for version in ["1.2.3", "1.2.4", "1.2.5"] {
        h.publish(Tool::Claude, version);
        assert_eq!(h.run(&[Tool::Claude], false).await, 0);
    }
    let profiles = h.profiles();
    let generations = profiles.directory(Tool::Claude).join("generations");
    assert_eq!(fs::read_dir(&generations).unwrap().count(), 2);
    let abandoned = generations.join("abandoned");
    fs::create_dir(&abandoned).unwrap();
    fs::write(abandoned.join("marker"), "candidate").unwrap();
    h.run(&[Tool::Claude], true).await;
    assert!(abandoned.exists(), "a check touched a candidate generation");
    h.run(&[Tool::Claude], false).await;
    assert!(!abandoned.exists());
    for name in ["current", "previous"] {
        let target = profiles.link(Tool::Claude, name).unwrap().unwrap();
        assert!(target.is_symlink());
        assert!(target.exists());
    }
}

#[tokio::test]
async fn update_uses_the_shown_tool_release_and_refuses_a_changed_observation() {
    let (mut h, _) = Harness::pending_upgrade().await;
    assert_eq!(h.run(&[Tool::Claude], true).await, 0);
    let release = h.state(Tool::Claude).latest_release.unwrap();
    let target = release.fingerprint(&h.f.config.vendor).unwrap();
    let apply = Job::Vendor(Operation::Apply([(Tool::Claude, target.clone())].into()));
    h.publish(Tool::Claude, "1.2.5");
    assert_eq!(
        worker::execute_with_metadata(&h.f.config, apply, Some(&h.metadata))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        h.state(Tool::Claude).installed_version.as_deref(),
        Some("1.2.4")
    );
    assert_eq!(h.run(&[Tool::Claude], true).await, 0);
    let builds = h.calls();
    let stale = Job::Vendor(Operation::Apply([(Tool::Claude, target)].into()));
    assert_eq!(
        worker::execute_with_metadata(&h.f.config, stale, Some(&h.metadata))
            .await
            .unwrap(),
        1
    );
    assert_eq!(h.calls(), builds);
    assert!(
        h.state(Tool::Claude)
            .error
            .unwrap()
            .contains("observed release changed")
    );
}
#[tokio::test]
async fn corrupt_state_and_busy_tools_do_not_abort_other_updates_or_overwrite_owners() {
    let h = Harness::new();
    let profiles = h.profiles();
    profiles.initialize(Tool::Pi).unwrap();
    fs::write(profiles.directory(Tool::Pi).join("status.json"), "broken").unwrap();
    profiles.initialize(Tool::Claude).unwrap();
    fs::write(
        profiles.directory(Tool::Claude).join("status.json"),
        "active owner",
    )
    .unwrap();
    let _held = lock(&profiles.directory(Tool::Claude).join("update.lock"), true)
        .unwrap()
        .unwrap();
    assert_eq!(h.run(&Tool::ALL, false).await, 1);
    assert_eq!(
        fs::read(profiles.directory(Tool::Claude).join("status.json")).unwrap(),
        b"active owner"
    );
    assert_eq!(h.installed(Tool::Codex).as_deref(), Some("1.2.3"));
    assert!(vendor::control(&h.f.config, &Operation::Rollback(Tool::Claude)).is_err());
    assert!(vendor::control(&h.f.config, &Operation::Resume(Tool::Claude)).is_err());
    let pointer = profiles.directory(Tool::Pi).join("current");
    for target in [
        profiles.directory(Tool::Pi).join("generations/../profile"),
        h.f.root().join("outside/profile"),
    ] {
        std::os::unix::fs::symlink(target, &pointer).unwrap();
        assert!(profiles.link(Tool::Pi, "current").is_err());
        fs::remove_file(&pointer).unwrap();
    }
    // Status identity is mandatory; optional-field serialization details are not.
    for value in [json!({}), json!({"tool": "codex"})] {
        h.f.write_json("ai/vendor/pi/status.json", &value);
        assert!(profiles.status(Tool::Pi).is_err());
    }
}
#[tokio::test]
async fn unsafe_generation_pointers_never_delete_outside_the_tool() {
    let h = Harness::new();
    let p = h.profiles();
    p.initialize(Tool::Claude).unwrap();
    let outside = h.f.root().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("protected"), "keep").unwrap();
    std::os::unix::fs::symlink(
        outside.join("profile"),
        p.directory(Tool::Claude).join("current"),
    )
    .unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    assert_eq!(fs::read(outside.join("protected")).unwrap(), b"keep");
    fs::remove_file(p.directory(Tool::Claude).join("current")).unwrap();
    std::os::unix::fs::symlink(
        &outside,
        p.directory(Tool::Claude).join("generations/escape"),
    )
    .unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 1);
    assert!(outside.join("protected").exists());
}
#[tokio::test]
async fn cancellation_cleans_candidate_groups_and_releases_all_locks() {
    let h = Harness::new();
    h.f.write_json("metadata.json", &serde_json::to_value(&h.metadata).unwrap());
    h.f.mark("pause-vendor-pi");
    let mut child = tokio::process::Command::from(h.f.worker("ai-update"))
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_for(&h.f.root().join("started")).await;
    assert_eq!(terminate(&mut child, 10).await.code(), Some(143));
    assert_eq!(h.job()["status"], "interrupted");
    assert!(h.profiles().installed(Tool::Pi).unwrap().is_none());
    assert!(h.state(Tool::Pi).build_failure.is_none());
    assert_eq!(
        fs::read_dir(h.profiles().directory(Tool::Pi).join("generations"))
            .unwrap()
            .count(),
        0
    );
    for tool in Tool::ALL {
        assert!(
            lock(&h.profiles().directory(tool).join("update.lock"), false)
                .unwrap()
                .is_some()
        );
    }
    assert!(
        lock(&h.f.root().join("state/jobs/ai-tools.lock"), false)
            .unwrap()
            .is_some()
    );
}
#[test]
fn native_ai_cli_has_no_production_configuration_or_execution_override() {
    for (command, expected) in [
        ("check", Operation::Update(vec![Tool::Antigravity], true)),
        ("update", Operation::Update(vec![Tool::Antigravity], false)),
        ("rollback", Operation::Rollback(Tool::Antigravity)),
        ("resume", Operation::Resume(Tool::Antigravity)),
    ] {
        assert_eq!(
            Operation::parse(&[command.into(), "antigravity".into()]).unwrap(),
            expected
        );
    }
    for args in [vec!["--help"], vec!["--version"]] {
        assert!(cli(env!("CARGO_BIN_EXE_ai-tools"), &args).status.success());
    }
    for args in [
        vec![],
        vec!["--config", "/tmp/evil", "update"],
        vec!["update", "unknown"],
        vec!["rollback", "all"],
        vec!["resume"],
        vec!["status", "--json"],
        vec!["exec", "bash"],
    ] {
        assert!(Operation::parse(&strings(&args)).is_err());
        assert_eq!(
            cli(env!("CARGO_BIN_EXE_ai-tools"), &args).status.code(),
            Some(2)
        );
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ai-tools"))
        .env_clear()
        .env("PATH", "/missing")
        .arg("status")
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        option_env!("UPDATE_WORKER_CONFIG_FILE").is_some()
    );
}

#[tokio::test]
async fn app_panel_pin_holds_independent_ai_profile_and_unpin_uses_latest_release() {
    let (mut h, current) = Harness::pending_upgrade().await;
    let policy = update_worker::policy::Policy {
        package: "claude-code".into(),
        source: "unstable".into(),
        architecture: "x86_64-linux".into(),
        lane: update_worker::policy::Lane::Ai,
        wait_seconds: 0,
        pin: None,
    };
    h.f.config.package_registry.architecture = policy.architecture.clone();
    h.f.config.package_registry.sources.insert(
        "unstable".into(),
        "github:NixOS/nixpkgs/nixos-unstable".into(),
    );
    h.f.config
        .package_registry
        .packages
        .push(update_worker::availability::Package {
            sources: vec!["unstable".into()],
            policy,
            attribute: vec!["claude-code".into()],
        });
    let request = PolicyChange {
        package: "claude-code".into(),
        source: "unstable".into(),
        pin: Some(Pin::Installed),
        expected_revision: 0,
    };
    update_worker::policy_service::update(&h.f.config, request.clone()).unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 0);
    assert_eq!(h.pointer("current"), current);
    assert_eq!(h.state(Tool::Claude).phase, ToolPhase::Current);
    update_worker::policy_service::update(
        &h.f.config,
        PolicyChange {
            pin: None,
            expected_revision: 1,
            ..request
        },
    )
    .unwrap();
    assert_eq!(h.run(&[Tool::Claude], false).await, 0);
    assert_eq!(h.installed(Tool::Claude).as_deref(), Some("1.2.4"));
    assert_ne!(h.pointer("current"), current);
}
