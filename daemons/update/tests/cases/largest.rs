//! The largest answers that the worker's own bounds allow, against the limit that each method
//! declares. One that is too large is refused in words and never cut, and then the page would
//! stay empty for as long as the system is as it is.
//!
//! Where the worker has no bound of its own, the number here is far more than a computer has.
use shelllist_daemon_core::api::Call;
use shelllist_update_status::{
    HISTORY_LIMIT, HISTORY_MAX_BYTES, JOB_MAX_BYTES, RunRecord, Stored as _,
};
use update_api::{
    examples,
    generations::{
        Declaration, Effect, GenerationPage, JobSeen, LocalComparison, Lock, Page, PageContent,
    },
    observations, overview,
    pending::PendingItem,
    reader, session,
    software::{Applications, Candidate, Installed, ToolReport},
};

fn text(length: usize) -> String {
    "x".repeat(length)
}
fn some(length: usize) -> Option<String> {
    Some(text(length))
}
fn many<T: Clone>(count: usize, one: &T) -> Vec<T> {
    vec![one.clone(); count]
}

/// Whether an answer fits, with how large it is where it does not.
fn fits<C: Call>(result: C::Result) {
    let body = C::write_answer(&Ok(result));
    assert!(
        body.is_ok(),
        "{}: {:?} of {}",
        C::NAME,
        body.err(),
        C::MOST_ANSWER
    );
}

/// A path in the store, or of a file.
const PATH: usize = 512;
/// What a failure of the worker says at most (`vendor/model.rs`).
const FAILURE: usize = 8000;
const TOOLS: usize = 5;
const SOURCES: usize = 16;
const PACKAGES: usize = 512;

fn tool() -> ToolReport {
    let mut tool = examples::tool();
    tool.error = some(FAILURE);
    tool.hold.as_mut().unwrap().reason = text(FAILURE);
    let failure = tool.build_failure.as_mut().unwrap();
    (failure.error, failure.derivation) = (text(FAILURE), some(PATH));
    tool
}

/// `application_releases/inventory.rs`: each field has its most, and the whole file has 1 MiB.
fn package() -> Installed {
    let Applications::Known(inventory) = examples::software().applications else {
        unreachable!();
    };
    let mut it = inventory.packages[0].clone();
    let package = &mut it.package;
    (package.scope, package.name) = (text(80), text(160));
    (package.version, package.package_id) = (some(80), some(256));
    (package.store_path, package.channel) = (some(PATH), some(80));
    let others = 80 + 160 + 80 + 256 + PATH + 80;
    let left = 1024 * 1024 / PACKAGES - others;
    package.desktop_ids = many(left / 160, &text(160));
    let release = it.release.as_mut().unwrap();
    (release.version, release.source) = (some(80), text(256));
    release.error = some(512);
    it
}

fn applications() -> Applications {
    let Applications::Known(mut inventory) = examples::software().applications else {
        unreachable!();
    };
    inventory.packages = many(PACKAGES, &package());
    Applications::Known(inventory)
}

fn report() -> overview::Report {
    let mut report = examples::report();
    report.applications = applications();
    report.tools[0].report = tool();
    report.tools = many(TOOLS, &report.tools[0]);
    report.system.errors = many(16, &text(FAILURE));
    report.baseline.reasons = many(16, &text(FAILURE));
    if let overview::Inputs::Known(inputs) = &mut report.inputs {
        inputs[0].name = text(160);
        inputs[0].reference = some(256);
        // `contracts/version-observations.md` has that bound.
        *inputs = many(64, &inputs[0]);
    }
    report
}

#[test]
fn what_is_installed_and_how_it_stands() {
    fits::<reader::Report>(report());
    let mut software = examples::software();
    software.applications = applications();
    software.tools = many(TOOLS, &tool());
    fits::<reader::Software>(software.clone());
    fits::<session::Software>(software);
    let mut overview = examples::overview();
    overview.report = overview::Reported::Known(Box::new(report()));
    overview.issues[0].error = text(8192);
    overview.issues = many(50, &overview.issues[0]);
    fits::<session::Overview>(overview);
}

/// `pending.rs` of `shelllist-update-status`: the file of it has 128 KiB.
fn pending() -> Vec<PendingItem> {
    let mut item = examples::pending().items[0].clone();
    (item.key, item.name) = (text(200), text(160));
    (item.from, item.to, item.target) = (some(160), some(160), some(PATH));
    let size = item.key.len() + item.name.len() + 2 * 160 + PATH;
    many((128 * 1024 / size).min(256), &item)
}

#[test]
fn the_list_of_the_systems_with_the_next_update() {
    let mut list = examples::generations();
    list.items[0].generation.system = text(PATH);
    list.items = many(50, &list.items[0]);
    let next = list.next_update.as_mut().unwrap();
    next.pending.items = pending();
    next.pending.errors = many(64, &text(2000));
    next.plans[0].items = pending();
    next.plans = many(2, &next.plans[0]);
    let attempt = next.attempt.as_mut().unwrap();
    (attempt.items, attempt.error) = (pending(), some(4000));
    attempt.blocker.as_mut().unwrap().reason = text(4000);
    let mut job = examples::job();
    job.error = some(JOB_MAX_BYTES);
    next.job = JobSeen::Recorded(Box::new(job));
    fits::<reader::List>(list.clone());
    fits::<session::Generations>(list);
}

/// Each page with the most rows, and beside it what is known about updates.
#[test]
fn every_page_of_a_system() {
    for &page in Page::ALL {
        let mut it: GenerationPage = examples::generation_page(page);
        let updates = it.updates.as_mut().unwrap();
        updates.tools = many(TOOLS, &tool());
        updates.policies[0].pin = some(160);
        updates.policies = many(PACKAGES, &updates.policies[0]);
        let availability = updates.availability.as_mut().unwrap();
        let candidate = Candidate {
            package: text(256),
            source: text(80),
            version: text(80),
            release: text(160),
            ..availability.candidates[0].clone()
        };
        // For 100 policies the newest one of each source, and the one that is chosen.
        availability.candidates = many(100 * (4 + 1), &candidate);
        for source in 0..SOURCES {
            let why = text(2000);
            availability.errors.insert(format!("{source}"), why);
        }
        match &mut it.content {
            PageContent::System { parts, .. } => *parts = many(64, &parts[0]),
            PageContent::Packages(rows) => {
                let row = &mut rows[0];
                row.package = package().package;
                // Of 32 that one package may have.
                row.package.desktop_ids = many(32, &text(160));
                row.comparison = Some(LocalComparison::Failed {
                    repository: text(PATH),
                    why: text(2000),
                });
                *rows = many(100, &rows[0]);
            }
            PageContent::Libraries(paths) => *paths = many(100, &text(PATH)),
            PageContent::Changes { changes, .. } => {
                let change = &mut changes[0];
                let path = some(PATH);
                (change.system_before, change.system_after) = (path.clone(), path.clone());
                (change.log, change.error) = (path, some(4000));
                *changes = many(20, &changes[0]);
            }
            PageContent::Locks(locks) => {
                let lock = Lock {
                    detail: text(1000),
                    declaration: Some(Declaration {
                        what: text(160),
                        kind: some(32),
                        why: text(1000),
                        added: some(10),
                        review_by: some(10),
                    }),
                    effect: None,
                    ..locks[0].clone()
                };
                *locks = many(256, &lock);
                locks[0].effect = Some(Effect {
                    summary: text(200),
                    detail: text(4000),
                });
            }
            PageContent::Nothing(_) => unreachable!(),
        }
        fits::<reader::Page>(it.clone());
        fits::<session::Generation>(it);
    }
}

/// `shelllist-update-status` and the store bound each run and how many of them there are.
#[test]
fn everything_that_root_has_written_down() {
    let mut run = examples::run();
    run.components[0].error = some(8192);
    run.components[0].incident = None;
    run.components = many(7, &run.components[0]);
    let size = |run: &RunRecord| run.encode().unwrap().len();
    let left = HISTORY_MAX_BYTES - size(&run);
    run.job.error = some(left.min(JOB_MAX_BYTES) - 1024);
    assert!(size(&run) > HISTORY_MAX_BYTES - 2048, "{}", size(&run));
    fits::<observations::History>(Some(many(HISTORY_LIMIT + 128, &run)));
    let mut release = examples::releases()[0].clone();
    (release.version, release.error) = (some(80), some(512));
    fits::<observations::Releases>(Some(many(PACKAGES, &release)));
}
