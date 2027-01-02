//! Made-up values with every optional part present and no two numbers alike.
use crate::{
    building::*,
    generations::*,
    history::{HistoryEntry, HistoryPage, RunIssue, RunLog},
    observations::*,
    overview::*,
    params::{
        Action, GenerationParams, GenerationsParams, HistoryParams, OutcomeFilter, Pin,
        PolicyChange, PolicyParams,
    },
    pending::*,
    refusals::WhyNot,
    runs::*,
    software::*,
};
use std::collections::BTreeMap;

fn some(text: &str) -> Option<String> {
    Some(text.into())
}

#[must_use]
pub fn job() -> JobStatus {
    JobStatus {
        schema_version: 1,
        id: "run-1".into(),
        operation: "update".into(),
        status: JobState::Completed,
        phase: Phase::Activated,
        started_at: 101,
        updated_at: 102,
        finished_at: Some(103),
        exit_code: Some(0),
        pid: 104,
        boot_id: "boot".into(),
        process_start: "105".into(),
        error: some("something to look at"),
    }
}

#[must_use]
pub fn run() -> RunRecord {
    RunRecord {
        schema_version: 1,
        lane: Lane::AiTools,
        notification_owner: NotificationOwner::Desktop,
        job: job(),
        components: vec![ComponentResult {
            name: "pi".into(),
            before: some("1.0"),
            after: some("1.1"),
            changed: true,
            phase: "activated".into(),
            error: some("not everything"),
            incident: some("pi:build:abc"),
        }],
    }
}

#[must_use]
pub fn history() -> HistoryPage {
    HistoryPage {
        available: true,
        revision: "0123456789abcdef0123456789abcdef".into(),
        total: 201,
        retain_through: 202,
        entries: vec![HistoryEntry {
            outcome: run().outcome(),
            record: run(),
            title: "AI tools updated".into(),
            failed_stage: some("build"),
            deployed: Some(true),
            issues: vec![RunIssue {
                component: Some(0),
                failed_at: 203,
                recovered_at: Some(204),
                recovered_run_id: some("run-2"),
            }],
        }],
        cursor: some("0123456789abcdef0123456789abcdef:1"),
        error: some("one record could not be read"),
        awaits_restart: true,
    }
}

#[must_use]
pub fn history_params() -> HistoryParams {
    HistoryParams {
        query: "after:2026-12-01 pi".into(),
        cursor: history().cursor,
        run_id: some("run-1"),
        limit: Some(20),
        lane: Some(Lane::System),
        outcome: Some(OutcomeFilter::Is(Outcome::Failed)),
        anchor_ids: vec!["run-1".into()],
    }
}

#[must_use]
pub fn log() -> RunLog {
    RunLog {
        run_id: "run-1".into(),
        text: "building\n".into(),
        truncated: true,
    }
}

fn item(key: &str, name: &str) -> PendingItem {
    PendingItem {
        key: key.into(),
        kind: "input".into(),
        name: name.into(),
        from: some("aaaaaaa"),
        to: some("bbbbbbb"),
        target: some("bbbbbbbbbbbbbbbb"),
        from_at: Some(301),
        to_at: Some(302),
        channel: "stable".into(),
        behind_days: Some(303),
        since: Some(304),
    }
}

#[must_use]
pub fn pending() -> PendingSet {
    PendingSet {
        schema_version: 1,
        id: "0123456789abcdef".into(),
        checked_at: Some(305),
        items: vec![item("input:nixpkgs", "NixOS"), item("input:sops", "sops")],
        waiting: vec![WaitingItem {
            key: "package:editor".into(),
            name: "editor".into(),
            from: some("1.0"),
            to: some("2.0"),
            eligible_at: 306,
            channel: some("unstable"),
            behind_days: Some(307),
        }],
        errors: vec!["one source is not there".into()],
    }
}

fn behind() -> Behind {
    Behind {
        days: Some(401),
        latest: "2.0".into(),
        since: Some(402),
    }
}

fn restart() -> Restart {
    Restart {
        needed: true,
        changed: vec!["kernel".into()],
        running_kernel: some("6.18.60"),
        installed_kernel: some("6.18.63"),
        booted_kernel: some("6.18.61"),
    }
}

fn generation() -> Generation {
    Generation {
        id: 501,
        system: "/nix/store/abc-system".into(),
        created_at: Some(502),
        active: true,
        booted: false,
        next_boot: true,
    }
}

const REVISION: &str = "1111111111111111";

#[must_use]
pub fn generations() -> Generations {
    Generations {
        revision: REVISION.into(),
        items: vec![Listed {
            generation: generation(),
            matches: Some(503),
        }],
        total: 504,
        next_offset: Some(50),
        next_update: Some(Box::new(NextUpdate {
            pending: pending(),
            plans: vec![Plan {
                id: pending().id,
                without: some("input:sops"),
                items: vec![item("input:nixpkgs", "NixOS")],
            }],
            attempt: Some(Attempt {
                schema_version: 1,
                plan: pending().id,
                items: pending().items,
                started_at: 505,
                finished_at: Some(506),
                outcome: AttemptOutcome::Failed,
                step: AttemptStep::Build,
                changed: false,
                error: some("it failed"),
                blocker: Some(Blocker {
                    item: some("input:sops"),
                    name: some("sops"),
                    derivation: some("sops-1.0"),
                    lock: some("sops"),
                    reason: "sops-1.0 failed to build".into(),
                }),
                system_before: some("/nix/store/old"),
                system_after: some("/nix/store/new"),
                restart_needed: Some(true),
            }),
            job: JobSeen::Recorded(Box::new(job())),
            blocked: Some(WhyNot::LockChanged),
            recovery: true,
            checked_at: Some(507),
            restart: restart(),
        })),
    }
}

#[must_use]
pub fn generations_params() -> GenerationsParams {
    GenerationsParams {
        page: Page::Libraries,
        query: "glibc".into(),
        offset: 50,
        revision: some(REVISION),
    }
}

#[must_use]
pub fn generation_params(page: Page) -> GenerationParams {
    GenerationParams {
        generation: 501,
        page,
        query: "edit".into(),
        offset: 100,
        revision: some(REVISION),
    }
}

fn point(at: u64) -> Option<Point> {
    Some(Point {
        revision: format!("{at:040}"),
        at,
    })
}

fn package() -> Package {
    Package {
        scope: "system".into(),
        name: "codex".into(),
        version: some("1.0"),
        package_id: some("codex"),
        store_path: some("/nix/store/abc-codex-1.0"),
        desktop_ids: vec!["codex.desktop".into()],
        kind: some("command-line"),
        vendor_tool: some("codex"),
        update_route: some("vendor"),
        channel: some("stable"),
    }
}

fn content(page: Page) -> PageContent {
    match page {
        Page::System => PageContent::System {
            parts: vec![SystemPart {
                name: "NixOS".into(),
                version: some("26.05"),
                package: some("linux"),
                input: Some(BaseInput {
                    name: "nixpkgs".into(),
                    title: "NixOS".into(),
                    follows: "nixos-26.05".into(),
                    channel: Channel::Stable,
                    pinned: false,
                    installed: point(601),
                    latest: point(602),
                    eligible: point(603),
                    eligible_at: Some(604),
                    behind_days: Some(605),
                    checked_at: Some(606),
                    error: some("not reached"),
                }),
                running: some("6.18.60"),
                behind: Some(behind()),
            }],
            restart: Some(restart()),
            inputs_error: some("the lock cannot be read"),
        },
        Page::Local | Page::Applications => PageContent::Packages(vec![PackageRow {
            package: package(),
            comparison: Some(LocalComparison::Compared {
                repository: "/home/test/Projects/codex".into(),
                version: some("1.1"),
                revision: "abc".into(),
                dirty: true,
                source_hash: "def".into(),
                unchanged: Some(false),
            }),
            behind: Some(behind()),
        }]),
        Page::Libraries => PageContent::Libraries(vec!["/nix/store/abc-glibc".into()]),
        Page::Changes => PageContent::Changes {
            changes: vec![Change {
                operation: some("rollback"),
                started_at: Some(701),
                finished_at: Some(702),
                status: some("completed"),
                outcome: some("SUCCESS"),
                exit_code: Some(0),
                deployed: Some(true),
                system_before: some("/nix/store/old"),
                system_after: some("/nix/store/new"),
                failed_stage: some("activate"),
                error: some("a warning"),
                log: some("/home/test/rebuild.log"),
            }],
            previous_system: some("/nix/store/old"),
        },
        Page::Locks => PageContent::Locks(vec![Lock {
            name: "editor".into(),
            kind: "package-pin".into(),
            detail: "kept at 1.0".into(),
            file: some("locks.nix"),
            line: Some(801),
            since: Some(802),
            declaration: Some(Declaration {
                what: "editor".into(),
                kind: some("package-pin"),
                why: "2.0 is slow".into(),
                added: some("2026-10-01"),
                review_by: some("2027-02-01"),
            }),
            effect: Some(Effect {
                summary: "in the way".into(),
                detail: "it does not build".into(),
            }),
        }]),
    }
}

#[must_use]
pub fn generation_page(page: Page) -> GenerationPage {
    GenerationPage {
        revision: REVISION.into(),
        generation: generation(),
        page,
        content: content(page),
        total: 901,
        next_offset: Some(902),
        updates: Some(Updates {
            availability: Some(Availability {
                candidates: vec![Candidate {
                    package: "codex".into(),
                    source: "provider".into(),
                    version: "1.1".into(),
                    release: "1.1".into(),
                    available_since: 903,
                    age_basis: AgeBasis::PackagePublication,
                    sequence: 904,
                }],
                checked_at: BTreeMap::from([("stable".into(), 905)]),
                errors: BTreeMap::from([("unstable".into(), "not reached".into())]),
            }),
            policies: vec![policy()],
            tools: vec![tool()],
        }),
    }
}

fn policy() -> Policy {
    Policy {
        package: "codex".into(),
        source: "provider".into(),
        architecture: "x86_64-linux".into(),
        lane: PolicyLane::Ai,
        wait_seconds: 0,
        pin: some("1.0"),
    }
}

#[must_use]
pub fn policy_params() -> PolicyParams {
    PolicyParams {
        package: "codex".into(),
        store_path: some("/nix/store/abc-codex-1.0"),
    }
}

#[must_use]
pub fn package_policy() -> PackagePolicy {
    PackagePolicy {
        revision: 1001,
        policy: policy(),
        choices: vec![Choice {
            release: "sha".into(),
            version: "1.0".into(),
        }],
        sources: vec!["provider".into()],
        tool: Some(tool()),
    }
}

#[must_use]
pub fn tool() -> ToolReport {
    ToolReport {
        tool: Tool::Codex,
        phase: ToolPhase::Held,
        installed_version: some("1.0"),
        latest_version: some("1.1"),
        latest_first_seen: Some(1101),
        latest_release: Some(ToolRelease {
            version: "1.1".into(),
            source: "https://example.org/codex".into(),
            published_at: some("2026-12-24"),
        }),
        comparison: Some(Comparison::Newer),
        origin: "vendor".into(),
        last_activation: Some(1102),
        last_successful_check: Some(1103),
        last_attempt: Some(1104),
        hold: Some(Hold {
            since: 1105,
            reason: "went back by hand".into(),
        }),
        stale: true,
        error: some("it did not build"),
        build_failure: Some(BuildFailure {
            derivation: some("/nix/store/abc-codex.drv"),
            error: "it did not build".into(),
            deterministic: true,
            first_failed_at: 1106,
            last_failed_at: 1107,
            attempts: 3,
            retry_at: Some(1108),
        }),
    }
}

fn applications() -> Applications {
    Applications::Known(Inventory {
        active_system: "/nix/store/abc-system".into(),
        observed_at: 1201,
        packages: vec![Installed {
            package: package(),
            release: Some(Release {
                version: some("1.1"),
                source: "https://example.org/releases".into(),
                checked_at: Some(1202),
                attempted_at: Some(1203),
                stale: true,
                error: some("not reached"),
            }),
        }],
        total: 1204,
    })
}

#[must_use]
pub fn software() -> Software {
    Software {
        applications: applications(),
        tools: vec![tool()],
    }
}

#[must_use]
pub fn report() -> Report {
    Report {
        observed_at: 1301,
        system: SystemState {
            active: some("/nix/store/current"),
            booted: some("/nix/store/booted"),
            profile: some("/nix/store/staged"),
            staged_for_next_boot: Some(true),
            staged_since: Some(1302),
            pending_transaction: true,
            last_successful_check: Some(1303),
            errors: vec!["one path cannot be read".into()],
        },
        baseline: Baseline {
            valid: Some(false),
            approved_at: Some(1304),
            revision: some("abc"),
            reasons: vec!["the lock is another one".into()],
            error: some("not everything could be read"),
        },
        inputs: Inputs::Known(vec![LockedInput {
            name: "nixpkgs".into(),
            reference: some("nixos-26.05"),
            revision: some("abc"),
            revision_at: Some(1305),
            policy: InputPolicy::Delayed,
        }]),
        tools: vec![ToolState {
            report: tool(),
            fallbacks: Some(vec![Fallback {
                scope: "system".into(),
                version: some("0.9"),
            }]),
        }],
        timers: Timers::Known(vec![Timer {
            unit: "nixos-update-check-all.timer".into(),
            next_at: Some(1306),
            last_at: Some(1307),
        }]),
        repository: RepositoryState::Known(Repository {
            revision: some("abc"),
            branch: some("main"),
            upstream: some("origin/main"),
            ahead: Some(1308),
            behind: Some(1309),
            dirty: true,
            shallow: false,
            observed_at: 1310,
        }),
        configuration: "/home/test/configuration".into(),
        applications: applications(),
        builds: Some(build_settings()),
        power: Power::Battery,
        battery: Battery::Low,
    }
}

#[must_use]
pub fn build_settings() -> BuildSettings {
    BuildSettings {
        in_background: true,
        on_battery: false,
    }
}

#[must_use]
pub fn build_change() -> BuildChange {
    BuildChange {
        settings: BuildSettings::default(),
        warning: StopWarning::Accepted,
    }
}

#[must_use]
pub fn builds_saved() -> BuildsSaved {
    BuildsSaved {
        settings: BuildSettings::default(),
        stops: true,
    }
}

#[must_use]
pub fn background_build() -> BackgroundBuild {
    BackgroundBuild {
        plan: pending().id,
        state: BuildState::Failed {
            why: "it failed".into(),
        },
        since: 1504,
    }
}

#[must_use]
pub fn update() -> Action {
    Action::Update {
        plan: pending().id,
        warning: PowerWarning::Accepted,
    }
}

#[must_use]
pub fn overview() -> Overview {
    Overview {
        report: Reported::Known(Box::new(report())),
        history_available: true,
        history_error: some("one record could not be read"),
        issues: vec![OpenIssue {
            run_id: "run-1".into(),
            lane: Lane::AiToolsStale,
            component: "pi".into(),
            incident: some("pi:build:abc"),
            error: "it did not build".into(),
            failed_at: 1401,
        }],
        issue_total: 1402,
    }
}

#[must_use]
pub fn state() -> UpdateState {
    UpdateState {
        available: true,
        jobs: vec![UpdateJob {
            lane: Lane::System,
            operation: "update".into(),
            status: JobState::Running,
            phase: Some(Phase::Building),
            started_at: 1501,
            finished_at: Some(1502),
            exit_code: Some(1),
            error: some("it failed"),
        }],
        error: some("these are the last known ones"),
        builds: Some(build_settings()),
        background: Some(background_build()),
        awaits_restart: true,
        history: 1503,
        state_directory: "/var/lib/nixos-delayed-updates-v2".into(),
    }
}

#[must_use]
pub fn policy_change() -> PolicyChange {
    PolicyChange {
        package: "codex".into(),
        source: "provider".into(),
        pin: Some(Pin::Installed),
        expected_revision: 4,
    }
}

#[must_use]
pub fn lane_jobs() -> Vec<LaneJob> {
    vec![
        LaneJob {
            lane: Lane::System,
            job: JobSeen::Recorded(Box::new(job())),
        },
        LaneJob {
            lane: Lane::AiTools,
            job: JobSeen::NotRecorded,
        },
        LaneJob {
            lane: Lane::AiToolsStale,
            job: JobSeen::Unreadable {
                why: "it is broken".into(),
            },
        },
    ]
}

#[must_use]
pub fn releases() -> Vec<CheckedRelease> {
    vec![CheckedRelease {
        source: ReleaseSource::Github {
            repo: "example/editor".into(),
            tag_prefix: "v".into(),
        },
        version: some("1.1"),
        checked_at: Some(1601),
        attempted_at: 1602,
        error: some("not reached"),
    }]
}
