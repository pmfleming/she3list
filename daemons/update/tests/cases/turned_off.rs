//! Building in the background is turned off while such a build runs, before one begins and when
//! one has just ended. Root's program is asked over its socket as a process of its own, the
//! build is one too, and the test plays systemd between the two.
use super::{
    services::{POLICY, ends, over, start},
    update::{background, build_ahead, choose, on_mains, plan},
};
use crate::common::{Fixture, journal::Running, wait_for};
use shelllist_daemon_core::{blocking_caller::NoAnswer, socket::Refused};
use std::time::Duration;
use update_api::{
    UpdatePolicy,
    building::{BuildChange, BuildSettings, BuildState, BuildsSaved, StopWarning},
    policy::SetBuilds,
    refusals::NotSaved,
};
use update_worker::building::{self, UNIT};

const PATIENCE: Duration = Duration::from_secs(20);
const ON: BuildSettings = BuildSettings {
    in_background: true,
    on_battery: false,
};
const OFF: BuildSettings = BuildSettings {
    in_background: false,
    on_battery: false,
};

/// What root answers who wants this from now on.
fn set(
    f: &Fixture,
    settings: BuildSettings,
    warning: StopWarning,
) -> Result<BuildsSaved, NotSaved> {
    let (stream, child) = start(f, POLICY);
    let mut root = over(UpdatePolicy, stream);
    let change = BuildChange { settings, warning };
    let answer = root.call::<SetBuilds>(&change, PATIENCE);
    drop(root);
    ends(child);
    answer.map_err(|why| match why {
        NoAnswer::Refused(Refused::Said(why)) => why,
        why => panic!("it was not refused in words: {why}"),
    })
}

fn saved(settings: BuildSettings, stops: bool) -> Result<BuildsSaved, NotSaved> {
    Ok(BuildsSaved { settings, stops })
}

fn now(f: &Fixture) -> BuildSettings {
    building::chosen(&f.config).unwrap()
}

/// How often systemd was told to do this with the unit that builds.
fn told(f: &Fixture, what: &str) -> usize {
    let asked = ["--no-block", what, UNIT];
    f.calls().iter().filter(|it| **it == asked).count()
}

/// A build that the computer began by itself, in the middle of it.
async fn building_by_itself() -> (Fixture, crate::common::upower::UPower, Running) {
    let (f, upower) = on_mains().await;
    f.effect("systemctl", "systemctl");
    choose(&f, true, false);
    f.mark("hold-build");
    let build = Running::build_pending(&f);
    wait_for(&f.root().join("started")).await;
    (f, upower, build)
}

/// "Cancel" is not to ask again: nothing has changed then, and the build goes on to its end.
#[tokio::test]
async fn who_turns_it_off_is_warned_of_the_build_that_runs_and_can_leave_it() {
    use StopWarning::NotShown;
    let (f, _upower, build) = building_by_itself().await;
    let id = plan(&f);
    assert_eq!(set(&f, OFF, NotShown), Err(NotSaved::BuildRuns));
    assert_eq!(now(&f), ON);
    // What stops nothing needs no warning.
    let on_battery = BuildSettings {
        on_battery: true,
        ..ON
    };
    assert_eq!(set(&f, on_battery, NotShown), saved(on_battery, false));
    assert_eq!(set(&f, ON, NotShown), saved(ON, false));
    assert_eq!(told(&f, "stop"), 0);
    assert_eq!(background(&f), Some((id.clone(), BuildState::Begun)));
    f.mark("release-build");
    build.ends().await;
    assert_eq!(background(&f), Some((id, BuildState::Built)));
}

/// It is written down that the person stopped it, nothing begins it again while it is off, and
/// it begins again when it is turned on.
#[tokio::test]
async fn who_goes_on_stops_the_build_until_it_is_turned_on_again() {
    use StopWarning::{Accepted, NotShown};
    let (f, _upower, build) = building_by_itself().await;
    let id = plan(&f);
    assert_eq!(set(&f, OFF, Accepted), saved(OFF, true));
    assert_eq!((now(&f), told(&f, "stop")), (OFF, 1));
    build.is_told_to_end();
    let (status, said) = build.end().await;
    assert_eq!(status.code(), Some(143), "{said:#?}");
    let stopped = Some((id.clone(), BuildState::Stopped));
    assert_eq!(background(&f), stopped, "{said:#?}");
    std::fs::remove_file(f.root().join("hold-build")).unwrap();
    let calls = f.calls().len();
    build_ahead(&f).await.unwrap();
    assert_eq!(f.calls().len(), calls, "it was begun again");
    assert_eq!(background(&f), stopped);
    assert_eq!(set(&f, ON, NotShown), saved(ON, false));
    assert_eq!(f.calls().last().unwrap(), &["--no-block", "start", UNIT]);
    build_ahead(&f).await.unwrap();
    assert_eq!(background(&f), Some((id, BuildState::Built)));
}

/// Where nothing runs there is nothing to warn of, and the word for it means nothing.
#[tokio::test]
async fn without_a_build_it_is_turned_off_at_once() {
    let (f, _upower) = on_mains().await;
    f.effect("systemctl", "systemctl");
    for warning in [StopWarning::NotShown, StopWarning::Accepted] {
        choose(&f, true, false);
        assert_eq!(set(&f, OFF, warning), saved(OFF, false));
        assert_eq!(now(&f), OFF);
    }
    assert_eq!(told(&f, "stop"), 0);
}

/// The build ends by itself between the warning and the word.
#[tokio::test]
async fn a_build_that_has_ended_by_then_is_not_stopped_and_stays_built() {
    let (f, _upower, build) = building_by_itself().await;
    let id = plan(&f);
    let refused = set(&f, OFF, StopWarning::NotShown);
    assert_eq!(refused, Err(NotSaved::BuildRuns));
    f.mark("release-build");
    build.ends().await;
    assert_eq!(set(&f, OFF, StopWarning::Accepted), saved(OFF, false));
    assert_eq!(told(&f, "stop"), 0);
    assert_eq!(background(&f), Some((id, BuildState::Built)));
}

/// An update that the person began is not a build in the background.
#[tokio::test]
async fn an_update_by_hand_is_neither_warned_of_nor_stopped() {
    let (f, _upower) = on_mains().await;
    f.effect("systemctl", "systemctl");
    choose(&f, true, false);
    f.mark("hold-build");
    let update = Running::start(&f, &["update", &plan(&f)]);
    wait_for(&f.root().join("started")).await;
    assert_eq!(set(&f, OFF, StopWarning::NotShown), saved(OFF, false));
    assert_eq!(told(&f, "stop"), 0);
    f.mark("release-build");
    update.ends().await;
    assert_eq!(f.profile("active"), f.root().join("candidate"));
}

/// Where systemd does not stop it nobody says that it was: everything is as before.
#[tokio::test]
async fn a_build_that_cannot_be_stopped_goes_on_and_the_setting_stays() {
    let (f, _upower, build) = building_by_itself().await;
    f.mark("fail-systemctl");
    let refused = set(&f, OFF, StopWarning::Accepted);
    assert_eq!(refused, Err(NotSaved::NotStopped));
    assert_eq!(now(&f), ON);
    f.mark("release-build");
    build.ends().await;
    assert!(matches!(background(&f), Some((_, BuildState::Built))));
}

/// Root's program was ended after it had written the setting, or the disk was so slow that its
/// time was over. Whoever asks again has the build stopped, and was warned before.
#[tokio::test]
async fn a_build_that_still_runs_when_it_is_off_already_is_stopped_by_asking_again() {
    let (f, _upower, build) = building_by_itself().await;
    let id = plan(&f);
    choose(&f, false, false);
    assert_eq!(set(&f, OFF, StopWarning::NotShown), saved(OFF, true));
    assert_eq!(told(&f, "stop"), 1);
    build.is_told_to_end();
    assert_eq!(build.end().await.0.code(), Some(143));
    assert_eq!(background(&f), Some((id, BuildState::Stopped)));
}

/// The look and the word are one: whoever comes second finds what the first has decided.
#[tokio::test]
async fn a_build_and_who_turns_it_off_do_not_miss_each_other() {
    // It is turned off while a build is about to begin: that one does not begin.
    let (f, _upower) = on_mains().await;
    f.effect("systemctl", "systemctl");
    choose(&f, true, false);
    let calls = f.calls().len();
    let decides = building::decide(&f.config, PATIENCE).unwrap();
    let build = Running::build_pending(&f);
    // It has looked at everything by then, and waits for its turn.
    wait_for(&f.config.state_directory.join("update/ahead")).await;
    choose(&f, false, false);
    // Longer than root's program would wait for it: a build has the time.
    std::thread::sleep(Duration::from_millis(1500));
    drop(decides);
    build.ends().await;
    assert_eq!(f.calls().len(), calls, "a build was begun");
    assert_eq!(background(&f), None);

    // A build begins while somebody is about to turn it off: then they are warned.
    choose(&f, true, false);
    let decides = building::decide(&f.config, PATIENCE).unwrap();
    let answer = std::thread::scope(|scope| {
        let asked = scope.spawn(|| set(&f, OFF, StopWarning::NotShown));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!asked.is_finished(), "nobody waits for who decides");
        let path = f.config.state_directory.join("update/build-runs.lock");
        let _runs = update_worker::fs::lock(&path, true).unwrap().unwrap();
        drop(decides);
        asked.join().unwrap()
    });
    assert_eq!(answer, Err(NotSaved::BuildRuns));
    assert_eq!(now(&f), ON);
}
