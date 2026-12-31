use crate::{
    audio::controller::{AudioCommand, AudioController},
    brightness::BrightnessService,
    hyprland::HyprlandClient,
    media::MediaService,
    power,
    protocol::control_wire::{self, EnabledRequest, ProfileActionRequest, ProfileRequest},
    protocol::display_wire::{self, Failure as DisplayFailure},
    protocol::{
        Refusal,
        session_controls::{self, WorkspaceRequest},
    },
    state::StateStore,
    updates,
};
use bar_api::{
    replies::ErrorCode,
    status::{
        self,
        audio::{AudioState, DeltaRequest, MuteRequest},
        brightness::{BrightnessState, PercentRequest},
        media::{MediaRequest, Operation, operation},
    },
};
use serde_json::Value;

pub(super) struct DesktopEffects {
    state: StateStore,
    hyprland: HyprlandClient,
    audio: Option<AudioController>,
    brightness: BrightnessService,
    media: MediaService,
}

impl DesktopEffects {
    pub(super) fn new(
        state: StateStore,
        media: MediaService,
        brightness: BrightnessService,
    ) -> Self {
        Self {
            state: state.clone(),
            hyprland: HyprlandClient::default(),
            audio: crate::audio::control(state),
            brightness,
            media,
        }
    }

    pub(super) fn without_audio(
        state: StateStore,
        media: MediaService,
        brightness: BrightnessService,
    ) -> Self {
        Self {
            state,
            hyprland: HyprlandClient::default(),
            audio: None,
            brightness,
            media,
        }
    }

    pub(super) async fn display_layout(&self, method: &str, params: Value) -> Value {
        let result = crate::display_policy::layout_action(method, params, &self.state).await;
        display_wire::reply(result, DisplayFailure::Layout)
    }

    pub(super) async fn display_focus(&self, method: &str, params: Value) -> Value {
        let result = crate::display_policy::focus::action(method, params, &self.state).await;
        display_wire::reply(result, DisplayFailure::Focus)
    }

    pub(super) async fn display_policy_set(&self, params: Value) -> Value {
        let policy = request!(
            params,
            crate::display_policy::DisplayPolicy,
            "displayPolicy.set"
        );
        let result = crate::display_policy::set(policy, &self.state).await;
        display_wire::reply(result, DisplayFailure::Policy)
    }

    pub(super) async fn updates_refresh(&self) -> Value {
        session_controls::updates(updates::refresh_default(&self.state).await)
    }
    pub(super) async fn power_profile_set(&self, params: Value) -> Value {
        let request = request!(params, ProfileRequest, "powerProfile.set");
        let battery = self.state.read(|s| s.battery.clone()).await;
        self.power_profile_result(power::set_profile(&request.profile, &battery).await)
            .await
    }
    pub(super) async fn power_profile_resume_automatic(&self) -> Value {
        let battery = self.state.read(|s| s.battery.clone()).await;
        self.power_profile_result(power::resume_automatic(&battery).await)
            .await
    }

    pub(super) async fn power_profile_set_battery_aware(&self, params: Value) -> Value {
        let request = request!(params, EnabledRequest, "powerProfile.setBatteryAware");
        self.power_profile_result(power::set_battery_aware(request.enabled).await)
            .await
    }
    pub(super) async fn power_profile_set_action_enabled(&self, params: Value) -> Value {
        let request = request!(
            params,
            ProfileActionRequest,
            "powerProfile.setActionEnabled"
        );
        self.power_profile_result(power::set_action_enabled(&request.action, request.enabled).await)
            .await
    }
    async fn power_profile_result(
        &self,
        value: anyhow::Result<crate::model::PowerProfileState>,
    ) -> Value {
        let response = control_wire::power_profile(&value);
        if let Ok(state) = value {
            self.state.update_power_profile(state).await;
        }
        response
    }
    async fn apply_audio(&self, command: AudioCommand) -> Result<AudioState, Refusal> {
        let audio = self.audio.as_ref().ok_or_else(|| {
            Refusal::new(ErrorCode::UnsupportedDomain, "audio belongs to bar-daemon")
        })?;
        let result = audio.execute(command).await;
        result.map_err(|message| Refusal::new(ErrorCode::AudioOperationFailed, message))
    }
    pub(super) async fn focus_workspace(&self, params: Value) -> Value {
        let request = request!(params, WorkspaceRequest, "workspace.focus");
        session_controls::workspace(
            &request,
            self.hyprland
                .focus_workspace(request.workspace_id, request.on_current_monitor)
                .await,
        )
    }
}

impl status::Handler for DesktopEffects {
    type Error = Refusal;

    async fn media_operation(
        &self,
        request: MediaRequest,
        _: Option<String>,
    ) -> Result<Operation, Refusal> {
        let invalid = |message| Refusal::new(ErrorCode::ValidationError, message);
        let name = request.operation.as_str();
        let preference = match name {
            operation::CYCLE => Some(self.media.cycle(&self.state).await),
            operation::AUTOMATIC => Some(self.media.select(&self.state, None).await),
            operation::SELECT => {
                let Some(id) = request.player_id.as_deref() else {
                    return Err(invalid("media.select requires player_id"));
                };
                Some(self.media.select(&self.state, Some(id)).await)
            }
            operation::SET_MODE => {
                let (Some(id), Some(mode)) = (request.player_id.as_deref(), request.mode) else {
                    return Err(invalid("media.set-mode requires player_id and mode"));
                };
                Some(self.media.set_mode(&self.state, id, mode).await)
            }
            _ => None,
        };
        if let Some(result) = preference {
            return session_controls::preference(name, result);
        }
        let player_id = match request.player_id {
            Some(player_id) => Some(player_id),
            None => self.state.read(|s| s.media.active_player.clone()).await,
        };
        let player_id = player_id.as_deref();
        if name == operation::SEEK {
            let Some(offset) = request.offset_seconds else {
                return Err(invalid("media.seek requires offset_seconds"));
            };
            let result = self.media.seek(player_id, offset).await;
            return session_controls::playback(name, Some(offset), result);
        }
        session_controls::playback(name, None, self.media.operation(player_id, name).await)
    }

    async fn adjust_audio(
        &self,
        request: DeltaRequest,
        _: Option<String>,
    ) -> Result<AudioState, Refusal> {
        self.apply_audio(AudioCommand::Adjust(request.delta_percent))
            .await
    }

    async fn set_audio_muted(
        &self,
        request: MuteRequest,
        _: Option<String>,
    ) -> Result<AudioState, Refusal> {
        self.apply_audio(AudioCommand::SetMuted(request.muted))
            .await
    }

    async fn set_input_muted(
        &self,
        request: MuteRequest,
        _: Option<String>,
    ) -> Result<AudioState, Refusal> {
        self.apply_audio(AudioCommand::SetInputMuted(request.muted))
            .await
    }

    async fn adjust_brightness(
        &self,
        request: DeltaRequest,
        _: Option<String>,
    ) -> Result<BrightnessState, Refusal> {
        session_controls::brightness(self.brightness.adjust(request.delta_percent).await)
    }

    async fn set_brightness(
        &self,
        request: PercentRequest,
        _: Option<String>,
    ) -> Result<BrightnessState, Refusal> {
        session_controls::brightness(self.brightness.set(request.percent).await)
    }
}
