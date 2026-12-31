//! Changes of the displays. Every answer has the state that they led to.
use crate::{
    display_policy::{
        self, DisplayPolicyState, LayoutAction, ensure_enabled, focus, layout_action, published,
    },
    protocol::{self, Refusal, sleep_wire::failed},
    state::StateStore,
};
use bar_api::{
    Call,
    displays::{
        self as wire, DisplayPolicy, Method, SetPolicy,
        focus::{Empty, Patch},
        layout::{Preview, Token},
        profiles,
    },
    replies::ErrorCode,
};
use serde_json::Value;

/// Without control of the displays, only one method looks at its parameters first.
pub(super) async fn answer(state: &StateStore, method: &str, params: Value) -> Value {
    if method != SetPolicy::NAME
        && let Err(error) = ensure_enabled()
    {
        return failed(code(method))(error).reply();
    }
    answer!(wire, &DisplayApi(state), method, params)
}

fn code(method: &str) -> ErrorCode {
    match Method::parse(method) {
        Some(Method::SetPolicy) => ErrorCode::DisplayPolicyFailed,
        Some(Method::SetFocus | Method::ResetFocus) => ErrorCode::DisplayFocusFailed,
        _ => ErrorCode::DisplayLayoutFailed,
    }
}

struct DisplayApi<'a>(&'a StateStore);

type Answer = Result<wire::DisplayPolicyState, Refusal>;

fn done(result: anyhow::Result<DisplayPolicyState>, code: ErrorCode) -> Answer {
    result.map(published).map_err(failed(code))
}

impl DisplayApi<'_> {
    async fn layout(&self, action: LayoutAction) -> Answer {
        let result = layout_action(action, self.0).await;
        done(result, ErrorCode::DisplayLayoutFailed)
    }

    async fn focus(&self, values: Option<wire::focus::Values>) -> Answer {
        let result = focus::action(values, self.0).await;
        done(result, ErrorCode::DisplayFocusFailed)
    }
}

impl wire::Handler for DisplayApi<'_> {
    type Error = Refusal;

    async fn edit_profiles(&self, request: profiles::Request, _: Option<String>) -> Answer {
        let result = display_policy::profile_action(request, self.0).await;
        done(result, ErrorCode::DisplayLayoutFailed)
    }

    async fn set_policy(&self, policy: DisplayPolicy, _: Option<String>) -> Answer {
        let result = display_policy::set(policy, self.0).await;
        done(result, ErrorCode::DisplayPolicyFailed)
    }

    async fn set_focus(&self, patch: Patch, _: Option<String>) -> Answer {
        self.focus(Some(patch.values)).await
    }

    async fn reset_focus(&self, _: Empty, _: Option<String>) -> Answer {
        self.focus(None).await
    }

    async fn preview_layout(&self, preview: Preview, _: Option<String>) -> Answer {
        self.layout(LayoutAction::Preview(preview)).await
    }

    async fn confirm_layout(&self, token: Token, _: Option<String>) -> Answer {
        self.layout(LayoutAction::Confirm(token.id)).await
    }

    async fn revert_layout(&self, token: Token, _: Option<String>) -> Answer {
        self.layout(LayoutAction::Revert(token.id)).await
    }
}
