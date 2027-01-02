//! What begins, what waits and what goes on where UPower does not say what the computer runs
//! on. That counts as the battery, also where the kernel says that there is mains power.
use super::update::{approved, background, begin, choose, on_mains, plan};
use crate::common::{
    journal::{Running, times},
    upower::{ENOUGH, LOW, NONE, UNKNOWN, UPower},
    wait_for,
};
use shelllist_daemon_core::socket::Refused;
use update_api::{
    building::{BuildState, Power, PowerWarning},
    params::Action,
    refusals::NotStarted,
};

const COUNTS: &str = "it counts as the battery";
const AGAIN: &str = "what the computer runs on is known again";

/// It is not there, or it is there and says nothing.
#[tokio::test]
async fn a_press_is_warned_where_upower_does_not_answer_and_goes_on_after_it() {
    use PowerWarning::{Accepted, NotShown};
    for silent in [false, true] {
        let mut f = approved().await;
        let upower = UPower::not_there(&mut f, ENOUGH).await;
        if silent {
            upower.comes().await;
            upower.is_silent(true);
        }
        f.effect("systemctl", "systemctl");
        let plan = plan(&f);
        let press = |warning| {
            let plan = plan.clone();
            begin(&f, Action::Update { plan, warning })
        };
        let calls = f.calls().len();
        let power = Power::Unknown;
        let warn_first = Err(Refused::Said(NotStarted::NotOnMains { power }));
        assert_eq!(press(NotShown).await, warn_first, "silent: {silent}");
        choose(&f, true, false);
        assert_eq!(press(NotShown).await, warn_first, "silent: {silent}");
        assert_eq!(f.calls().len(), calls, "something was started");
        press(Accepted).await.unwrap();
        choose(&f, false, true);
        press(NotShown).await.unwrap();
        assert_eq!(f.calls().len(), calls + 2);
        // It answers, and the kernel said all the time that there is mains power.
        choose(&f, false, false);
        if silent {
            upower.is_silent(false);
        } else {
            upower.comes().await;
        }
        press(NotShown).await.unwrap();
    }
}

/// UPower is there, and says itself that it does not know: that is no answer.
#[tokio::test]
async fn a_battery_that_upower_does_not_know_is_as_good_as_no_answer() {
    let mut f = approved().await;
    let upower = UPower::play(&mut f, UNKNOWN).await;
    f.effect("systemctl", "systemctl");
    let plan = plan(&f);
    let calls = f.calls().len();
    let warning = PowerWarning::NotShown;
    let refused = begin(
        &f,
        Action::Update {
            plan: plan.clone(),
            warning,
        },
    )
    .await;
    let power = Power::Unknown;
    assert_eq!(
        refused,
        Err(Refused::Said(NotStarted::NotOnMains { power }))
    );
    choose(&f, true, false);
    let mut waiting = Running::build_pending(&f);
    waiting.says(COUNTS).await;
    assert_eq!(f.calls().len(), calls, "something was begun");
    upower.goes().await;
    upower.becomes(ENOUGH).await;
    upower.comes().await;
    waiting.ends().await;
    assert_eq!(background(&f), Some((plan, BuildState::Built)));
}

/// For a computer that has none UPower says "none" of all batteries together, and the kernel
/// says mains power. It builds by itself, and nothing waits and nobody is warned.
#[tokio::test]
async fn a_computer_without_a_battery_builds_by_itself() {
    let mut f = approved().await;
    let _upower = UPower::play(&mut f, NONE).await;
    choose(&f, true, false);
    let id = plan(&f);
    let said = Running::build_pending(&f).ends().await;
    assert_eq!(background(&f), Some((id, BuildState::Built)));
    assert_eq!(times(&said, COUNTS), 0, "{said:#?}");
}

/// The build that nobody has pressed for waits as it does on battery, and begins when it is
/// known that there is mains power. The journal has both once.
#[tokio::test]
async fn a_build_by_itself_waits_until_upower_answers() {
    let mut f = approved().await;
    let upower = UPower::not_there(&mut f, ENOUGH).await;
    choose(&f, true, false);
    let id = plan(&f);
    let calls = f.calls().len();
    let mut waiting = Running::build_pending(&f);
    waiting.says(COUNTS).await;
    assert_eq!(f.calls().len(), calls, "something was begun");
    assert_eq!(background(&f), None, "a plan that waits was not tried");
    upower.comes().await;
    let said = waiting.ends().await;
    assert_eq!(background(&f), Some((id, BuildState::Built)));
    assert_eq!(
        (times(&said, COUNTS), times(&said, AGAIN)),
        (1, 1),
        "{said:#?}"
    );
}

/// What is known when UPower answers decides, and not what was so when the waiting began.
#[tokio::test]
async fn a_build_that_waits_for_upower_begins_only_as_it_is_chosen_by_then() {
    for (off, on_battery) in [(true, false), (false, true)] {
        let mut f = approved().await;
        let upower = UPower::not_there(&mut f, ENOUGH).await;
        choose(&f, true, false);
        let mut waiting = Running::build_pending(&f);
        waiting.says(COUNTS).await;
        let calls = f.calls().len();
        if off {
            choose(&f, false, false);
        }
        if on_battery {
            f.mark("on-battery");
        }
        upower.comes().await;
        waiting.ends().await;
        assert_eq!(f.calls().len(), calls, "something was begun");
        assert_eq!(background(&f), None);
    }
}

/// Who builds on battery too waits for nobody.
#[tokio::test]
async fn where_building_on_battery_is_chosen_nothing_waits_for_upower() {
    let f = approved().await;
    choose(&f, true, true);
    let id = plan(&f);
    let said = Running::build_pending(&f).ends().await;
    assert_eq!(background(&f), Some((id, BuildState::Built)));
    assert_eq!(times(&said, COUNTS), 1, "{said:#?}");
}

/// A build that runs goes on: only a low battery stops one, and nobody says that it is low.
/// When UPower is back and says so, that counts at once.
#[tokio::test]
async fn a_running_build_goes_on_without_upower_and_hears_it_when_it_is_back() {
    for low_at_its_return in [false, true] {
        let (f, upower) = on_mains().await;
        f.mark("on-battery");
        choose(&f, true, true);
        f.mark("hold-build");
        let id = plan(&f);
        let mut building = Running::build_pending(&f);
        wait_for(&f.root().join("started")).await;
        upower.goes().await;
        building.says(COUNTS).await;
        assert_eq!(background(&f), Some((id.clone(), BuildState::Begun)));
        let ended = if low_at_its_return {
            upower.becomes(LOW).await;
            upower.comes().await;
            BuildState::BatteryLow
        } else {
            f.mark("release-build");
            BuildState::Built
        };
        let said = building.ends().await;
        assert_eq!(background(&f), Some((id, ended)));
        assert_eq!(times(&said, COUNTS), 1, "{said:#?}");
        let back = usize::from(low_at_its_return);
        assert_eq!(times(&said, AGAIN), back, "{said:#?}");
    }
}

/// The update that a person has pressed for goes on in the same way, and is installed.
#[tokio::test]
async fn a_running_update_goes_on_without_upower() {
    let (f, upower) = on_mains().await;
    f.mark("hold-build");
    let id = plan(&f);
    let mut updating = Running::start(&f, &["update", &id]);
    wait_for(&f.root().join("started")).await;
    upower.goes().await;
    updating.says(COUNTS).await;
    f.mark("release-build");
    let said = updating.ends().await;
    assert_eq!(f.profile("active"), f.root().join("candidate"));
    assert_eq!(times(&said, COUNTS), 1, "{said:#?}");
}

/// Each press that UPower says nothing to is in the journal, once.
#[tokio::test]
async fn the_journal_says_that_upower_did_not_answer_a_press() {
    let f = approved().await;
    f.effect("systemctl", "systemctl");
    let (refused, journal) = super::services::press(&f, &plan(&f));
    let power = Power::Unknown;
    assert_eq!(refused, Err(NotStarted::NotOnMains { power }));
    assert_eq!(journal.matches(COUNTS).count(), 1, "{journal}");
}
