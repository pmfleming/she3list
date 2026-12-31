//! Reviewed upstream catalogues for projects without GitHub release objects.
//! No arbitrary URL/template input and no fallback to installed/Nix versions.
use anyhow::{Context, Result, ensure};
use serde_json::Value;

pub(super) fn archive_url(project: &str) -> Option<String> {
    let base = match project {
        "acl" | "attr" => "https://download.savannah.gnu.org/releases",
        "libfido2" => return Some("https://developers.yubico.com/libfido2/Releases/".into()),
        "coreutils" | "cpio" | "diffutils" | "findutils" | "gawk" | "glibc" | "grep" | "gzip"
        | "nano" | "ncurses" | "patch" | "sed" | "tar" | "texinfo" | "time" | "wget" | "which" => {
            "https://ftp.gnu.org/gnu"
        }
        _ => return None,
    };
    Some(format!("{base}/{project}/"))
}

pub(super) fn gnome_project(project: &str) -> bool {
    matches!(project, "adwaita-icon-theme" | "gnome-keyring")
}

// Compare decimal components, not lexical strings (9.10 > 9.9). Lettered
// prereleases, snapshots, signatures and patches are never release candidates.
fn numeric(version: &str) -> Option<Vec<u64>> {
    if version.len() > 80 || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    // Numeric parsing also rejects empty components and u64 overflow.
    version.split('.').map(|part| part.parse().ok()).collect()
}
fn latest<'a>(versions: impl Iterator<Item = (Vec<u64>, &'a str)>) -> Result<String> {
    versions
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, version)| version.to_owned())
        .context("No stable release found in upstream catalogue")
}

pub(super) fn electrum(bytes: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(bytes)?;
    latest(text.split("href=\"").skip(1).filter_map(|part| {
        let version = part.split_once('"')?.0.strip_suffix('/')?;
        let parts = numeric(version)?;
        (parts.len() >= 2).then_some((parts, version))
    }))
}

// Google's fixed update feed, not arbitrary caller-supplied XML. Read only
// release-channel build attributes; CDATA, patch URLs and beta channels cannot
// become versions. No entities, external resources or executable content.
pub(super) fn android_studio(bytes: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(bytes)?;
    ensure!(
        text.contains("<product name=\"Android Studio\">"),
        "Unexpected Android product"
    );
    let mut versions = Vec::new();
    for channel in text.split("<channel ").skip(1) {
        let Some((attrs, body)) = channel.split_once('>') else {
            continue;
        };
        if !attrs
            .split_whitespace()
            .any(|part| part == "status=\"release\"")
        {
            continue;
        }
        let body = body.split("</channel>").next().unwrap_or_default();
        for build in body.split("<build ").skip(1) {
            let attrs = format!(" {}", build.split('>').next().unwrap_or_default());
            let Some(version) = attrs
                .split(" version=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
            else {
                continue;
            };
            let version = version.split(" | ").last().unwrap_or_default();
            let (base, patch) = version.split_once(" Patch ").unwrap_or((version, "0"));
            if numeric(base).is_some_and(|parts| parts.len() == 3) && patch.parse::<u64>().is_ok() {
                versions.push(format!("{base}.{patch}"));
            }
        }
    }
    latest(
        versions
            .iter()
            .filter_map(|v| Some((numeric(v)?, v.as_str()))),
    )
}

pub(super) fn archive(project: &str, bytes: &[u8]) -> Result<String> {
    ensure!(archive_url(project).is_some(), "Unknown archive project");
    let text = std::str::from_utf8(bytes)?;
    let prefix = format!("{project}-");
    // These reviewed indexes publish double-quoted relative archive links.
    // Ignore display text, external links, subdirectories and signature files.
    latest(text.split("href=\"").skip(1).filter_map(|part| {
        let name = part.split_once('"')?.0.strip_prefix(&prefix)?;
        let version = [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.lz"]
            .iter()
            .find_map(|suffix| name.strip_suffix(suffix))?;
        let version = version.strip_suffix(".src").unwrap_or(version);
        Some((numeric(version)?, version))
    }))
}

pub(super) fn gnome(project: &str, value: &Value) -> Result<String> {
    ensure!(gnome_project(project), "Unknown GNOME project");
    ensure!(value[0] == 4, "Unsupported GNOME catalogue schema");
    let releases = value[1][project]
        .as_object()
        .context("Missing GNOME project releases")?;
    latest(releases.iter().filter_map(|(version, files)| {
        let parts = numeric(version)?;
        // Before GNOME 40, odd minor series and .90+ micro releases are
        // development snapshots. Modern prereleases use alpha/beta/rc names.
        let stable = parts[0] >= 40
            || (parts.get(1).is_some_and(|minor| minor % 2 == 0)
                && parts.get(2).is_none_or(|micro| *micro < 90));
        let has_archive = ["tar.xz", "tar.bz2", "tar.gz"].iter().any(|kind| {
            files[*kind]
                .as_str()
                .is_some_and(|path| path.ends_with(&format!("/{project}-{version}.{kind}")))
        });
        (stable && has_archive).then_some((parts, version.as_str()))
    }))
}
