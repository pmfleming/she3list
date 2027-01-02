//! For the tests: a state of every stream where everything optional is present.
use std::collections::BTreeMap;

use bar_api::{compositor::examples as compositor, examples};

use crate::{
    display_policy::{DisplayPolicyState, Output},
    model::{BarSnapshot, UpdateState},
    state::StateStore,
};

pub(crate) fn snapshot() -> BarSnapshot {
    let displays = compositor::displays();
    let output = |it: bar_api::compositor::displays::output::Output| Output {
        id: it.id,
        name: it.name,
        width: it.width,
        height: it.height,
        scale: it.scale,
        refresh_rate: it.refresh_rate,
        ..Default::default()
    };
    BarSnapshot {
        publications: BTreeMap::new(),
        theme: crate::theme::scheme(material_colors::color::Argb::from_u32(0xff008577), true),
        activity: bar_api::activity::examples::activity(),
        workspaces: compositor::workspaces(),
        workarea: compositor::work_area(),
        compositor: compositor::preferences(),
        media: examples::media(),
        audio: examples::audio(),
        brightness: examples::brightness(),
        battery: bar_api::power::examples::battery(),
        power_profile: bar_api::power::examples::power_profile(),
        power_sleep: bar_api::power::examples::power_sleep(),
        sleep_policy: bar_api::power::examples::sleep_policy(),
        display_policy: DisplayPolicyState {
            available: displays.available,
            baseline: displays.baseline,
            policy: displays.policy,
            status: displays.status,
            docking_state: displays.docking_state,
            error: displays.error,
            outputs: displays.outputs.into_iter().map(output).collect(),
            layout: displays.layout,
            focus: displays.focus,
            configured_outputs: displays.configured_outputs,
            profile_context: displays.profile_context,
            profile_reason: displays.profile_reason,
            profile_bindings: displays.profile_bindings,
        },
        osd_hardware: examples::osd_hardware(),
        notifications: bar_api::notifications::examples::notifications(),
        notification_active: bar_api::notifications::examples::active(),
        updates: UpdateState {
            available: true,
            ..Default::default()
        },
        timezone: bar_api::activity::examples::timezone(),
    }
}

pub(crate) async fn publish(state: &StateStore, snapshot: BarSnapshot) {
    state.update_theme(snapshot.theme).await;
    state.update_activity(snapshot.activity).await;
    state.update_workspaces(snapshot.workspaces).await;
    state.update_work_area(snapshot.workarea).await;
    state.update_preferences(snapshot.compositor).await;
    state.update_media(snapshot.media).await;
    state.update_audio(snapshot.audio).await;
    state.update_brightness(snapshot.brightness).await;
    state.update_battery(snapshot.battery).await;
    state.update_power_profile(snapshot.power_profile).await;
    state.update_power_sleep(snapshot.power_sleep).await;
    state.update_sleep_policy(snapshot.sleep_policy).await;
    state.update_display_policy(snapshot.display_policy).await;
    state.update_osd_hardware(snapshot.osd_hardware).await;
    state.update_notifications(snapshot.notifications).await;
    state
        .update_notification_active(snapshot.notification_active)
        .await;
    state.update_updates(snapshot.updates).await;
    state.update_timezone(snapshot.timezone).await;
}
