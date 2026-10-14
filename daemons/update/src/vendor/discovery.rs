//! Vendor metadata is bounded HTTPS input, never executable updater code.
use super::model::{Asset, Release, Tool, Version};
use crate::process::Runner;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256, Sha512};
use std::{collections::BTreeMap, future::Future, path::Path, time::Duration};

const LIMIT: usize = 2_000_000;
const CLAUDE: &str = "https://downloads.claude.ai/claude-code-releases";
const ANTIGRAVITY: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json";
pub trait Metadata: Sync {
    fn get(&self, url: &str) -> impl Future<Output = Result<Vec<u8>>> + Send;
}
pub struct Http {
    client: reqwest::Client,
    runner: Runner,
}
impl Http {
    pub fn new(ca_bundle: &Path, runner: &Runner) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .tls_built_in_root_certs(false)
            .timeout(Duration::from_secs(30))
            .user_agent("nixos-vendor-ai-tools/1")
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.url().scheme() != "https" {
                    attempt.error("insecure release metadata redirect")
                } else if attempt.previous().len() >= 5 {
                    attempt.error("too many metadata redirects")
                } else {
                    attempt.follow()
                }
            }));
        for certificate in reqwest::Certificate::from_pem_bundle(&std::fs::read(ca_bundle)?)? {
            builder = builder.add_root_certificate(certificate);
        }
        Ok(Self {
            client: builder.build()?,
            runner: runner.clone(),
        })
    }
    async fn download(&self, url: &str) -> Result<Vec<u8>> {
        self.runner.check_cancelled()?;
        let mut response = self.client.get(url).send().await?.error_for_status()?;
        ensure!(
            response
                .content_length()
                .is_none_or(|size| size <= LIMIT as u64),
            "release metadata exceeds size limit"
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= LIMIT,
                "release metadata exceeds size limit"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}
impl Metadata for Http {
    async fn get(&self, url: &str) -> Result<Vec<u8>> {
        tokio::select! {
            result = self.download(url) => result,
            _ = self.runner.interrupted() => anyhow::bail!("metadata request interrupted or timed out"),
        }
    }
}
fn sri(bytes: &[u8]) -> String {
    format!("sha256-{}", STANDARD.encode(bytes))
}
pub fn sha256(hex: &str) -> Result<String> {
    ensure!(
        hex.len() == 64 && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        "missing or invalid vendor SHA-256 checksum"
    );
    let bytes = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(sri(&bytes))
}
pub fn verify(bytes: &[u8], asset: &Asset) -> Result<()> {
    ensure!(
        (if asset.hash.starts_with("sha512-") {
            format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)))
        } else {
            sri(&Sha256::digest(bytes))
        }) == asset.hash,
        "vendor checksum mismatch for {}",
        asset.url
    );
    Ok(())
}
async fn json(client: &impl Metadata, url: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&client.get(url).await?)?)
}
async fn checked(client: &impl Metadata, asset: &Asset) -> Result<Value> {
    let bytes = client.get(&asset.url).await?;
    verify(&bytes, asset)?;
    Ok(serde_json::from_slice(&bytes)?)
}
fn string<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value[name]
        .as_str()
        .with_context(|| format!("missing string {name}"))
}
async fn claude(client: &impl Metadata) -> Result<Release> {
    let version = String::from_utf8(client.get(&format!("{CLAUDE}/latest")).await?)?
        .trim()
        .to_owned();
    let _: Version = version.parse()?;
    let source = format!("{CLAUDE}/{version}/manifest.json");
    let manifest = json(client, &source).await?;
    ensure!(
        manifest["version"] == version,
        "Claude manifest version mismatch"
    );
    let hash = sha256(string(&manifest["platforms"]["linux-x64"], "checksum")?)?;
    Ok(Release {
        tool: Tool::Claude,
        version: version.clone(),
        source,
        assets: BTreeMap::from([(
            "binary".into(),
            Asset {
                url: format!("{CLAUDE}/{version}/linux-x64/claude"),
                hash,
            },
        )]),
        published_at: None,
        npm_integrities: None,
    })
}
async fn antigravity(client: &impl Metadata) -> Result<Release> {
    let manifest = json(client, ANTIGRAVITY).await?;
    let version = string(&manifest, "version")?;
    let _: Version = version.parse()?;
    let url = string(&manifest, "url")?;
    // Accept only the versioned x86_64 Linux artifact in Google's official bucket.
    let build = url
        .strip_prefix(&format!(
            "https://storage.googleapis.com/antigravity-public/antigravity-cli/{version}-"
        ))
        .and_then(|s| s.strip_suffix("/linux-x64/cli_linux_x64.tar.gz"))
        .context("unexpected Antigravity asset URL")?;
    ensure!(
        !build.is_empty() && build.bytes().all(|b| b.is_ascii_digit()),
        "invalid Antigravity build ID"
    );
    let hex = string(&manifest, "sha512")?;
    ensure!(
        hex.len() == 128 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "missing or invalid vendor SHA-512 checksum"
    );
    let bytes = (0..128)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(Release {
        tool: Tool::Antigravity,
        version: version.to_owned(),
        source: ANTIGRAVITY.into(),
        assets: BTreeMap::from([(
            "archive".into(),
            Asset {
                url: url.into(),
                hash: format!("sha512-{}", STANDARD.encode(bytes)),
            },
        )]),
        published_at: None,
        npm_integrities: None,
    })
}
#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}
#[derive(Deserialize)]
struct GithubRelease {
    draft: bool,
    prerelease: bool,
    tag_name: String,
    assets: Vec<GithubAsset>,
    html_url: String,
    published_at: String,
}
fn asset(release: &GithubRelease, repo: &str, name: &str) -> Result<Asset> {
    let matches: Vec<_> = release
        .assets
        .iter()
        .filter(|asset| asset.name == name)
        .collect();
    ensure!(
        matches.len() == 1,
        "missing or ambiguous vendor asset: {name}"
    );
    let entry = matches[0];
    let url = format!(
        "https://github.com/{repo}/releases/download/{}/{name}",
        release.tag_name
    );
    ensure!(
        entry.browser_download_url == url,
        "unexpected vendor asset URL"
    );
    let digest = entry
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context("vendor did not publish a SHA-256 digest")?;
    Ok(Asset {
        url,
        hash: sha256(digest)?,
    })
}
async fn github_assets(
    client: &impl Metadata,
    tool: Tool,
    release: &GithubRelease,
    repo: &str,
    version: &str,
) -> Result<BTreeMap<String, Asset>> {
    let names = match tool {
        Tool::Codex => vec![(
            "archive",
            "codex-package-x86_64-unknown-linux-musl.tar.gz".into(),
        )],
        Tool::Pi => vec![
            ("package", "pi-coding-agent-install-package.json".into()),
            ("lock", "pi-coding-agent-install-package-lock.json".into()),
        ],
        Tool::T3 => vec![
            ("archive", format!("t3-{version}-linux-x64.tar.gz")),
            ("desktop", format!("T3-Code-{version}-amd64.deb")),
        ],
        Tool::Antigravity | Tool::Claude => anyhow::bail!("tool uses separate asset discovery"),
    };
    let sums = asset(
        release,
        repo,
        if tool == Tool::Codex {
            "codex-package_SHA256SUMS"
        } else {
            "SHA256SUMS"
        },
    )?;
    let bytes = client.get(&sums.url).await?;
    verify(&bytes, &sums)?;
    let checksums = checksums(&bytes)?;
    names
        .into_iter()
        .map(|(key, name)| {
            let selected = asset(release, repo, &name)?;
            ensure!(
                checksums
                    .get(name.as_str())
                    .is_none_or(|hash| hash == &selected.hash),
                "conflicting vendor checksums for {name}"
            );
            Ok((key.into(), selected))
        })
        .collect()
}
fn checksums(bytes: &[u8]) -> Result<BTreeMap<&str, String>> {
    std::str::from_utf8(bytes)?
        .lines()
        .map(|line| {
            let (digest, name) = line
                .split_once(char::is_whitespace)
                .context("malformed vendor checksum manifest")?;
            Ok((name.trim_start().trim_start_matches('*'), sha256(digest)?))
        })
        .collect()
}

async fn registry_integrity(client: &impl Metadata, name: &str, entry: &Value) -> Result<String> {
    let package = name
        .rsplit_once("node_modules/")
        .map_or(name, |(_, name)| name);
    let locked = string(entry, "version")?;
    let _: Version = locked.parse()?;
    let metadata = json(
        client,
        &format!("https://registry.npmjs.org/{package}/{locked}"),
    )
    .await?;
    ensure!(
        metadata["dist"]["tarball"] == entry["resolved"],
        "registry URL disagrees with Pi lock: {name}"
    );
    Ok(string(&metadata["dist"], "integrity")?.to_owned())
}

fn integrity(value: &str) -> bool {
    let Some(encoded) = value
        .strip_prefix("sha256-")
        .or_else(|| value.strip_prefix("sha512-"))
    else {
        return false;
    };
    let data = encoded.trim_end_matches('=');
    !data.is_empty()
        && data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}
async fn pi_integrities(
    client: &impl Metadata,
    assets: &BTreeMap<String, Asset>,
    version: &str,
) -> Result<BTreeMap<String, String>> {
    let package = checked(client, &assets["package"]).await?;
    let lock = checked(client, &assets["lock"]).await?;
    ensure!(
        package["dependencies"] == serde_json::json!({"@earendil-works/pi-coding-agent":version}),
        "Pi installer package does not select the release"
    );
    ensure!(
        lock["packages"]["node_modules/@earendil-works/pi-coding-agent"]["version"] == version,
        "Pi installer lock version mismatch"
    );
    let mut missing = BTreeMap::new();
    for (name, entry) in lock["packages"]
        .as_object()
        .context("missing Pi packages")?
    {
        if name.is_empty() {
            continue;
        }
        let resolved = string(entry, "resolved")?;
        ensure!(
            resolved.starts_with("https://registry.npmjs.org/")
                && matches!(
                    entry.get("link"),
                    None | Some(Value::Null | Value::Bool(false))
                ),
            "non-registry Pi dependency: {name}"
        );
        ensure!(
            entry["integrity"].is_null() || entry["integrity"].is_string(),
            "invalid Pi integrity type: {name}"
        );
        let hash: &str = match entry["integrity"].as_str().filter(|s| !s.is_empty()) {
            Some(hash) => hash,
            None => missing
                .entry(name.clone())
                .or_insert(registry_integrity(client, name, entry).await?),
        };
        ensure!(integrity(hash), "unpinned Pi dependency: {name}");
    }
    Ok(missing)
}
pub async fn discover(client: &impl Metadata, tool: Tool) -> Result<Release> {
    if tool == Tool::Claude {
        return claude(client).await;
    }
    if tool == Tool::Antigravity {
        return antigravity(client).await;
    }
    let repo = match tool {
        Tool::Codex => "openai/codex",
        Tool::Pi => "earendil-works/pi",
        Tool::T3 => "pingdotgg/t3code",
        Tool::Claude | Tool::Antigravity => anyhow::bail!("tool uses its own manifest"),
    };
    let release: GithubRelease = serde_json::from_slice(
        &client
            .get(&format!(
                "https://api.github.com/repos/{repo}/releases/latest"
            ))
            .await?,
    )?;
    ensure!(
        !release.draft && !release.prerelease,
        "refusing a draft or prerelease"
    );
    let version = release
        .tag_name
        .strip_prefix(if tool == Tool::Codex { "rust-v" } else { "v" })
        .context("unexpected release tag")?
        .to_owned();
    let _: Version = version.parse()?;
    let assets = github_assets(client, tool, &release, repo, &version).await?;
    let npm_integrities = if tool == Tool::Pi {
        Some(pi_integrities(client, &assets, &version).await?)
    } else {
        None
    };
    Ok(Release {
        tool,
        version,
        source: release.html_url,
        published_at: Some(release.published_at),
        assets,
        npm_integrities,
    })
}
