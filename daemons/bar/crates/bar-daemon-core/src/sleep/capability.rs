//! Logind capability values combine support, authorization and inhibition.
//! Never bypass inhibitors or prompt implicitly from an automatic action.
use anyhow::Result;
use bar_api::power::sleep::NotBegun;
use shelllist_daemon_tokio::frames::say;

pub(crate) fn configurable(value: &str) -> bool {
    matches!(
        value,
        "yes" | "challenge" | "inhibited" | "inhibitor-blocked" | "challenge-inhibitor-blocked"
    )
}

pub(crate) fn limitation(value: &str) -> Option<&'static str> {
    match value {
        "yes" => None,
        "challenge" => Some(
            "Authentication is required; non-interactive sleep is not authorized. Configure system policy before using this action.",
        ),
        "inhibited" | "inhibitor-blocked" => Some(
            "Sleep is temporarily inhibited; close or release the blocking application's inhibitor.",
        ),
        "challenge-inhibitor-blocked" => {
            Some("Sleep is inhibited and also requires authentication.")
        }
        "no" => Some("Sleep is disabled or denied by system policy."),
        "na" => Some("Sleep is not supported by the current system configuration."),
        _ => Some("Sleep capability is unknown; refusing an unconfirmed action."),
    }
}

pub(crate) fn require_authorized(value: &str) -> Result<()> {
    let Some(reason) = limitation(value) else {
        return Ok(());
    };
    let why = match value {
        "inhibited" | "inhibitor-blocked" => NotBegun::Inhibited,
        "challenge" | "challenge-inhibitor-blocked" | "no" => NotBegun::NotAllowed,
        _ => NotBegun::NotSupported,
    };
    Err(say(why, format!("{value}: {reason}")))
}
