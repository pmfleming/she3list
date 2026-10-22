//! Bounded, local-only configuration repository evidence. Never fetches or pulls.
use crate::{
    config::Config,
    job::now,
    process::Runner,
    source::{Source, text},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

fn parse(bytes: &[u8], shallow: bool) -> Result<Value> {
    ensure!(bytes.len() <= 32 * 1024, "Git status exceeds 32 KiB");
    let mut revision = None;
    let mut branch = None;
    let mut upstream = None;
    let mut ahead = None;
    let mut behind = None;
    let mut dirty = false;
    for line in bytes
        .split(|byte| *byte == 0)
        .filter(|line| !line.is_empty())
    {
        // Headers precede all records. Rename continuations are raw paths,
        // which can themselves start with '# branch.' and are not headers.
        if dirty || !line.starts_with(b"# ") {
            dirty = true;
            continue;
        }
        let line = std::str::from_utf8(line)?;
        if let Some(value) = line.strip_prefix("# branch.oid ") {
            if value != "(initial)" {
                revision = Some(value.to_owned());
            }
        } else if let Some(value) = line.strip_prefix("# branch.head ") {
            branch = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("# branch.upstream ") {
            upstream = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("# branch.ab ") {
            let (a, b) = value
                .split_once(' ')
                .ok_or_else(|| anyhow::anyhow!("Invalid Git distance"))?;
            ahead = Some(
                a.strip_prefix('+')
                    .ok_or_else(|| anyhow::anyhow!("Invalid ahead count"))?
                    .parse::<u32>()?,
            );
            behind = Some(
                b.strip_prefix('-')
                    .ok_or_else(|| anyhow::anyhow!("Invalid behind count"))?
                    .parse::<u32>()?,
            );
        }
    }
    ensure!(branch.is_some(), "Missing Git branch observation");
    if let Some(rev) = &revision {
        ensure!(
            [40, 64].contains(&rev.len()) && rev.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid Git revision"
        );
    }
    if shallow || upstream.is_none() {
        ahead = None;
        behind = None;
    }
    Ok(
        json!({"revision":revision,"branch":branch,"upstream":upstream,"ahead":ahead,"behind":behind,
        "dirty":dirty,"shallow":shallow,"target_observed_at":null}),
    )
}

pub(super) async fn report(config: &Config, runner: &Runner) -> Value {
    let source = Source { config, runner };
    let read = async {
        let args = [
            "--no-lazy-fetch",
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "--ahead-behind",
            "-z",
            "--untracked-files=normal",
        ];
        let before = source.git(&args).await?;
        let shallow = text(
            source
                .git(&["rev-parse", "--is-shallow-repository"])
                .await?,
        )?;
        ensure!(
            ["true", "false"].contains(&shallow.as_str()),
            "Invalid shallow status"
        );
        let mut value = parse(&before, shallow == "true")?;
        // Fence concurrent checkout/index/ref changes without inventing a remote
        // observation timestamp. These are cached local tracking refs only.
        ensure!(
            before == source.git(&args).await?,
            "Repository changed during observation"
        );
        value["available"] = json!(true);
        value["observed_at"] = json!(now());
        value["path"] = json!(config.flake_directory);
        value["error"] = Value::Null;
        Ok::<_, anyhow::Error>(value)
    };
    tokio::time::timeout(std::time::Duration::from_millis(750), read)
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("Repository observation timed out")))
        .unwrap_or_else(|error| json!({"available":false,"path":config.flake_directory,"error":format!("{error:#}")}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_distance_is_not_remote_freshness_and_shallow_counts_are_unknown() {
        let status = format!(
            "# branch.oid {}\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -4\0? untracked\0",
            "a".repeat(40)
        );
        let value = parse(status.as_bytes(), false).unwrap();
        assert_eq!(value["ahead"], 2);
        assert_eq!(value["behind"], 4);
        assert_eq!(value["dirty"], true);
        assert!(value["target_observed_at"].is_null());
        assert!(parse(status.as_bytes(), true).unwrap()["behind"].is_null());
        let detached = parse(b"# branch.oid (initial)\0# branch.head (detached)\0", false).unwrap();
        assert!(detached["upstream"].is_null());
        assert!(detached["ahead"].is_null());
        assert!(parse(b"# branch.oid invalid\0# branch.head main\0", false).is_err());
        assert!(parse(&vec![0; 32769], false).is_err());
    }
}
