//! For the test of root's units in a virtual machine (`nix/tests/units.nix`), and only there:
//! it asks root's real programs at their real sockets, as the person or somebody else, and
//! makes one update pending first. It prints what it was answered.
#![expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock is JSON, as Nix writes it, and the Nix module writes the configuration so"
)]
use anyhow::{Context, Result, bail};
use serde_json::json;
use shelllist_daemon_core::{BlockingCaller, api::Call as _};
use std::{fs, path::Path, time::Duration};
use update_api::{
    UpdateActions, UpdateObservations, UpdatePolicy,
    actions::Begin,
    building::{BuildChange, BuildSettings, PowerWarning, StopWarning},
    observations::{Background, Builds},
    params::Action,
    policy::{Set, SetBuilds},
};
use update_worker::{
    config::Config,
    deployed,
    fs::hash,
    job::now,
    pending,
    transaction::{Approval, write_approval},
    upstream,
};

const PATIENCE: Duration = Duration::from_secs(10);
const ACTIONS: &str = "/run/nixos-update-actions.sock";
const POLICY: &str = "/run/nixos-package-policy.sock";
const DAY: u64 = 24 * 60 * 60;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["prepare", config] => {
            let config = serde_json::from_slice(&fs::read(config)?)?;
            println!("{}", prepare(&config).await?);
        }
        ["press", plan] => press(plan, PowerWarning::NotShown)?,
        ["press-warned", plan] => press(plan, PowerWarning::Accepted)?,
        ["builds", background, battery] => {
            builds(background, battery, StopWarning::NotShown)?;
        }
        ["builds-warned", background, battery] => {
            builds(background, battery, StopWarning::Accepted)?;
        }
        ["policy"] => {
            let mut root = BlockingCaller::connect(UpdatePolicy, Path::new(POLICY), PATIENCE)?;
            println!("{:?}", root.call::<Set>(&Set::example(), PATIENCE));
        }
        ["builds"] => println!("{:?}", observations()?.call::<Builds>(&(), PATIENCE)),
        ["background"] => println!("{:?}", observations()?.call::<Background>(&(), PATIENCE)),
        _ => bail!(
            "prepare CONFIG | press PLAN | press-warned PLAN | builds [on|off BACKGROUND, on|off BATTERY] | builds-warned … | background | policy"
        ),
    }
    Ok(())
}

fn observations() -> Result<BlockingCaller<UpdateObservations>> {
    let socket = Path::new(shelllist_update_store::public::SOCKET);
    Ok(BlockingCaller::connect(
        UpdateObservations,
        socket,
        PATIENCE,
    )?)
}

/// `on` or `off` for each of the two.
fn builds(background: &str, battery: &str, warning: StopWarning) -> Result<()> {
    let settings = BuildSettings {
        in_background: background == "on",
        on_battery: battery == "on",
    };
    let change = BuildChange { settings, warning };
    let mut root = BlockingCaller::connect(UpdatePolicy, Path::new(POLICY), PATIENCE)?;
    println!("{:?}", root.call::<SetBuilds>(&change, PATIENCE));
    Ok(())
}

fn press(plan: &str, warning: PowerWarning) -> Result<()> {
    let action = Action::Update {
        plan: plan.into(),
        warning,
    };
    let mut root = BlockingCaller::connect(UpdateActions, Path::new(ACTIONS), PATIENCE)?;
    println!("{:?}", root.call::<Begin>(&action, PATIENCE));
    Ok(())
}

/// What a rebuild and a check would leave: what runs is approved, and a newer release of its
/// one input was seen long enough ago. Gives the plan.
async fn prepare(config: &Config) -> Result<String> {
    let (reference, old, new) = ("nixos-26.05", "a".repeat(40), "c".repeat(40));
    let input = |revision: &str, modified: u64, hash: &str| {
        json!({"type": "github", "owner": "NixOS", "repo": "nixpkgs", "rev": revision,
            "lastModified": modified, "narHash": hash})
    };
    let original = json!({"type": "github", "owner": "NixOS", "repo": "nixpkgs",
        "ref": reference});
    let lock = json!({"version": 7, "root": "root", "nodes": {
        "root": {"inputs": {"nixpkgs": "nixpkgs"}},
        "nixpkgs": {"original": original, "locked": input(&old, 1_000_000, "sha256-old")}}});
    let bytes = serde_json::to_vec_pretty(&lock)?;
    fs::create_dir_all(&config.flake_directory)?;
    fs::write(config.flake_directory.join("flake.lock"), &bytes)?;
    let deployed = deployed::record(config, &config.runner(), &bytes, &bytes).await?;
    let system = fs::canonicalize(&config.active_system).context("no running system")?;
    write_approval(
        config,
        &Approval {
            revision: old,
            system,
            lock_hash: hash(&bytes),
            source_hash: hash(b""),
            approved_at: Some(now()),
            deployed_lock: Some(deployed),
        },
    )?;
    let mut seen = upstream::Ledger::default();
    let reference = format!("github:NixOS/nixpkgs/{reference}");
    let mut newer = input(&new, 1_000_000 + 40 * DAY, "sha256-new");
    newer["__final"] = true.into();
    seen.record("nixpkgs", &reference, &newer, now() - 4 * DAY)?;
    seen.save(&config.packages_directory())?;
    let pending = pending::compute(config, now(), None);
    anyhow::ensure!(!pending.items.is_empty(), "nothing is pending: {pending:?}");
    Ok(pending.id)
}
