//! For the tests: a state of every stream where everything optional is present, and
//! reading an answer as its callers do.
use std::collections::BTreeMap;

use bar_api::{API, Call, WireError, examples, read_result, replies::ErrorCode};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    display_policy::DisplayPolicyState,
    model::{BarSnapshot, CompositorState, UpdateState, WorkAreaState, WorkspaceState},
    state::StateStore,
};

pub(crate) fn snapshot() -> BarSnapshot {
    let displays = examples::display_policy();
    BarSnapshot {
        publications: BTreeMap::new(),
        theme: crate::theme::scheme(material_colors::color::Argb::from_u32(0xff008577), true),
        activity: bar_api::activity::examples::activity(),
        workspaces: WorkspaceState {
            available: true,
            ..Default::default()
        },
        workarea: WorkAreaState {
            available: true,
            ..Default::default()
        },
        compositor: CompositorState {
            available: true,
            animations_enabled: Some(false),
            ..Default::default()
        },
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
            outputs: displays.outputs.into_iter().map(|it| it.observed).collect(),
            layout: displays.layout,
            focus: displays.focus,
            configured_outputs: displays.configured_outputs,
            profile_context: displays.profile_context,
            profile_reason: displays.profile_reason,
            profile_bindings: displays.profile_bindings,
        },
        osd_hardware: examples::osd_hardware(),
        notifications: examples::notifications(),
        notification_active: examples::notification_active(),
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
    state.update_compositor(snapshot.compositor).await;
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

/// What a daemon answered to the method `C`, or why it refused.
pub(crate) fn answered<C: Call>(reply: &Value) -> Result<C::Result, ErrorCode>
where
    C::Result: DeserializeOwned,
{
    read_result::<C>(API, &reply.to_string()).map_err(|error| match error {
        WireError::Refused(refusal) => ErrorCode::parse(&refusal.code).expect(&refusal.code),
        other => panic!("{}: {other}", C::NAME),
    })
}
