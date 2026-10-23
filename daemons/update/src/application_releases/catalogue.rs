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
    if version.is_empty() || version.len() > 80 {
        return None;
    }
    version
        .split('.')
        .map(|part| {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        })
        .collect()
}
fn latest<'a>(versions: impl Iterator<Item = &'a str>) -> Result<String> {
    versions
        .filter_map(|version| numeric(version).map(|key| (key, version)))
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, version)| version.to_owned())
        .context("No stable release found in upstream catalogue")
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
        Some(version.strip_suffix(".src").unwrap_or(version))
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
        (stable && has_archive).then_some(version.as_str())
    }))
}
