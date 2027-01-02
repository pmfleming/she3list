//! Made-up values with every optional part present and no two numbers alike.
use crate::model::{
    About, Advisory, BegunBy, Candidate, Category, Detail, Doing, Held, Inventory, Kind, Leftover,
    Observed, Policy, Reason, RootsIn, Run, Selection, Space, State, Trigger, Usage, WaitsFor,
    Work,
};

const PROJECT: &str = "/home/user/Projects/example";
const PROFILE: &str = "/home/user/Projects/example/target/debug";

#[must_use]
pub fn policy() -> Policy {
    Policy {
        auto_enabled: true,
        excluded_projects: vec!["/home/user/Projects/kept".into()],
        units_enabled: true,
        ..Policy::default()
    }
}

#[must_use]
pub fn state() -> State {
    State {
        work: Some(Work {
            doing: Doing::Cleanup,
            begun_by: BegunBy::Schedule,
        }),
        error: Some("The cleanup went through, but its record was not saved".into()),
        policy: policy(),
        switched_off: Some("The saved policy cannot be read".into()),
        live: Some(Space {
            total: 1_000,
            used: 600,
            available: 350,
        }),
        inventory: Some("1767139200000000000-4711".into()),
        last_run: Some("1767139100000000000-4711".into()),
        at_shutdown: Some(Selection {
            bytes: 11,
            candidates: 12,
        }),
        cannot_clean: Some("openat2: Function not implemented".into()),
        leftovers: vec![Leftover {
            path: Some("/home/user/.gradle/caches/8.14/transforms".into()),
            at: "/home/user/.local/state/she3list-storage/removals/1767139100-4711-0.gone".into(),
            kind: Some(Kind::Gradle),
            owner: Some("/home/user/.gradle/caches".into()),
            waits_for: WaitsFor::Unpinning,
        }],
        leftovers_left_out: 15,
        no_reserve: Some(
            "Too little room is kept for cleaning a full disk: \
             /home/user/.local/state/she3list-storage/reserve/3 is not the daemon's"
                .into(),
        ),
        advisories: vec![Advisory {
            about: About::NixGcRoots(RootsIn::Workspace),
            count: 21,
            bytes: Some(22),
            details: vec![Detail {
                path: PROJECT.into(),
                count: 23,
                bytes: Some(24),
            }],
            partial: true,
        }],
    }
}

#[must_use]
pub fn inventory() -> Inventory {
    Inventory {
        revision: "1767139200000000000-4711".into(),
        scanned_at: 1_767_139_200,
        complete: false,
        filesystem: Space {
            total: 1_001,
            used: 601,
            available: 351,
        },
        observed: Some(Observed {
            measured_at: 1_767_100_000,
            thorough: true,
            roots: vec!["/nix/store".into()],
        }),
        usage: vec![
            Usage {
                path: "/nix/store".into(),
                category: Category::ManagedElsewhere,
                bytes: 31,
                partial: true,
                unreadable: 32,
                measured_at: 1_767_100_000,
            },
            Usage {
                path: "/".into(),
                category: Category::NotMeasured,
                bytes: 33,
                partial: false,
                unreadable: 0,
                measured_at: 1_767_139_200,
            },
        ],
        candidates: vec![
            Candidate {
                bytes: 41,
                newest: 1_767_000_000,
                fingerprint: u64::MAX,
                protected: true,
                activity_blocked: true,
                reason: Reason::Held(Held::NotMeasured("Scan interrupted".into())),
                ..Candidate::of(PROFILE, PROJECT, Kind::Cargo)
            },
            Candidate {
                bytes: 42,
                newest: 1_766_000_000,
                eligible: true,
                reason: Reason::UnitsCold,
                units: Some(43),
                ..Candidate::of(format!("{PROFILE}/build"), PROJECT, Kind::CargoUnits)
            },
        ],
        errors: vec!["Candidate limit reached".into()],
        observation_notes: vec!["Mount excluded: /tmp/mnt".into()],
    }
}

#[must_use]
pub fn run() -> Run {
    Run {
        finished_at: 1_767_139_260,
        reclaimed: 51,
        removed: 52,
        skipped: 53,
        cancelled: true,
        timed_out: true,
        error: Some("Inventory unreadable".into()),
        details: vec!["Free space still below the target".into()],
        details_left_out: 54,
        partial: vec![PROFILE.into()],
        ..Run::begun(
            "1767139100000000000-4711".into(),
            Trigger::Pressure,
            1_767_139_200,
        )
    }
}
