// Cleaning towards a free-space target.
use super::*;

#[test]
fn pressure_rechecks_free_space_between_caches_and_stops_at_the_target() {
    use crate::model::GIB;
    let (_temp, config, _, at) = cold_projects(3);
    let snapshot = measured(&config, at, &idle);
    let order: Vec<_> = snapshot.candidates.iter().map(|c| c.path.clone()).collect();
    // The first changed after the scan: refused, and pressure goes on.
    fs::write(order[0].join("pkg/new.js"), "installed again").unwrap();
    // Low when planned and before each of the first two; the target is
    // reached before the third.
    let reads = Cell::new(0);
    let available = |_: &Path| {
        reads.set(reads.get() + 1);
        Ok(if reads.get() <= 3 {
            10 * GIB
        } else {
            200 * GIB
        })
    };
    let cleanup = Cleanup {
        config: &config,
        owners: Owners::All,
        activity: &idle,
        expired: &until_deadline,
        available: &available,
        proc: Path::new("/proc"),
        slice: crate::clean::SLICE,
    };
    let cancel = AtomicBool::new(false);
    let pressure = |trigger| {
        let _operation = state::lock(&config).unwrap();
        let run = cleanup.run(&config.policy, &snapshot, trigger, &cancel, 600, at);
        run.unwrap()
    };
    // Housekeeping finds nothing old enough.
    assert_eq!(pressure(Trigger::Housekeeping).removed, 0);
    reads.set(0);
    let run = pressure(Trigger::Pressure);
    assert_eq!((run.removed, run.skipped), (1, 1), "{:?}", run.details);
    assert!(noted(&run, "Artifact changed since scan"));
    assert_eq!(reads.get(), 4);
    assert_eq!(files(&order[0]), 2);
    assert_eq!(files(&order[1]), 0);
    assert_eq!(files(&order[2]), 1);
    // Unknown free space stops pressure before it removes anything.
    let unknown = |_: &Path| anyhow::bail!("statvfs failed");
    let cleanup = Cleanup {
        available: &unknown,
        ..cleanup
    };
    let _operation = state::lock(&config).unwrap();
    let run = cleanup.run(
        &config.policy,
        &snapshot,
        Trigger::Pressure,
        &cancel,
        600,
        at,
    );
    let run = run.unwrap();
    assert_eq!(run.removed, 0);
    assert!(noted(&run, "Free space unavailable"));
    assert_eq!(files(&order[2]), 1);
}

#[test]
fn a_pressure_run_goes_on_past_a_skipped_selection_to_other_cold_caches() {
    use crate::model::{GIB, replan};
    let (_temp, config, _, at) = cold_projects(3);
    let mut snapshot = measured(&config, at, &idle);
    let order: Vec<_> = snapshot.candidates.iter().map(|c| c.path.clone()).collect();
    // The oldest looks large enough to reach the target alone, so the
    // plan selects only it, and it changed after the scan.
    snapshot.candidates[0].bytes = 200 * GIB;
    let planned = replan(&snapshot, &config.policy, at, Trigger::Pressure, 10 * GIB);
    let selected: Vec<_> = planned.candidates.iter().filter(|c| c.eligible).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].path, order[0]);
    fs::write(order[0].join("pkg/new.js"), "installed again").unwrap();
    // Each cache removed stands in for 70 GiB: the target of 150 GiB is
    // reached once the other two are gone.
    let gone = || order.iter().filter(|m| files(m) == 0).count() as u64;
    let available = |_: &Path| Ok(10 * GIB + 70 * GIB * gone());
    let cleanup = Cleanup {
        available: &available,
        activity: &idle,
        ..Cleanup::live(&config)
    };
    let _operation = state::lock(&config).unwrap();
    let cancel = AtomicBool::new(false);
    let run = cleanup.run(
        &config.policy,
        &snapshot,
        Trigger::Pressure,
        &cancel,
        600,
        at,
    );
    let run = run.unwrap();
    assert_eq!((run.removed, run.skipped), (2, 1), "{:?}", run.details);
    assert!(noted(&run, "Artifact changed since scan"));
    assert_eq!(files(&order[0]), 2);
    assert_eq!(gone(), 2);
}
