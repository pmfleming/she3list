//! Wire contract for the wheel-only update action socket.
use serde::Deserialize;
use serde_json::Value;

pub const SOCKET: &str = "/run/nixos-update-actions.sock";
pub const REQUEST_LIMIT: u64 = 512;
pub const RESPONSE_LIMIT: u64 = 8192;

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub error: Option<String>,
}

/// Actions without arguments and the unit each one starts.
pub const UNITS: [(&str, &str); 5] = [
    ("check-system", "nixos-update-check-all.service"),
    ("check-ai-tools", "nixos-ai-tools-check.service"),
    (
        "check-applications",
        "nixos-update-application-releases.service",
    ),
    ("check-packages", "nixos-package-availability.service"),
    // Recover an interrupted deployment (the panel's `next_update.recovery`).
    ("recover", "nixos-update-recover.service"),
];
/// `update` starts an instance of `nixos-update-apply@.service` for a 16-hex plan identity.
pub const UPDATE_TEMPLATE: &str = "nixos-update-apply@";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    plan: Option<String>,
}

fn plan_identity(plan: &str) -> bool {
    plan.len() == 16 && plan.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validate a request into `(action, unit)` without any effect.
pub fn unit(params: Value) -> Result<(String, Option<String>), &'static str> {
    let request: Request = serde_json::from_value(params).map_err(|_| "Invalid update action")?;
    if request.tool.is_some() {
        return Err("Update actions do not take a tool");
    }
    if request.action == "update" {
        let plan = request
            .plan
            .ok_or("Update needs the pending plan it was shown")?;
        if !plan_identity(&plan) {
            return Err("Invalid pending plan identity");
        }
        return Ok((
            request.action,
            Some(format!("{UPDATE_TEMPLATE}{plan}.service")),
        ));
    }
    if request.plan.is_some() {
        return Err("Only update takes a plan");
    }
    if request.action == "reboot" {
        return Ok((request.action, None));
    }
    match UNITS.iter().find(|(name, _)| *name == request.action) {
        Some((_, unit)) => Ok((request.action, Some((*unit).into()))),
        None => Err("Unsupported update action"),
    }
}
