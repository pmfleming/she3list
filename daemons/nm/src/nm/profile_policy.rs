use std::collections::HashMap;

use anyhow::Result;
use zbus::OwnedVariant;

use super::ConnectionSettings;
use crate::error::{DomainError, ErrorOperation, FieldName, Rule, field_name};

/// The parameter that a key of `802-1x` comes from: of a connect, or of the update of a profile.
fn enterprise_field(operation: ErrorOperation, key: &str) -> FieldName {
    let update = operation == ErrorOperation::ProfileOperation;
    match key {
        "phase1-peaplabel" if update => {
            field_name!("settings.advanced.enterprise.phase1_peaplabel")
        }
        "phase1-peaplabel" => field_name!("enterprise.phase1_peaplabel"),
        "ca-cert" if update => field_name!("settings.advanced.enterprise.ca_cert"),
        "ca-cert" => field_name!("enterprise.ca_cert"),
        "client-cert" if update => field_name!("settings.advanced.enterprise.client_cert"),
        "client-cert" => field_name!("enterprise.client_cert"),
        "private-key" if update => field_name!("settings.advanced.enterprise.private_key"),
        "private-key" => field_name!("enterprise.private_key"),
        "ca-path" if update => field_name!("settings.advanced.enterprise.ca_path"),
        "ca-path" => field_name!("enterprise.ca_path"),
        "phase2-ca-path" if update => field_name!("settings.advanced.enterprise.phase2_ca_path"),
        "phase2-ca-path" => field_name!("enterprise.phase2_ca_path"),
        _ if update => field_name!("settings.advanced.enterprise"),
        _ => field_name!("enterprise"),
    }
}

/// PEAP label selection is a string enum, not a boolean. In particular "0"
/// must survive unchanged; omission/empty have separate edit semantics.
pub(super) fn validate_peaplabel(value: Option<&str>, operation: ErrorOperation) -> Result<()> {
    if matches!(value, None | Some("" | "0" | "1")) {
        return Ok(());
    }
    Err(DomainError::validation(
        operation,
        enterprise_field(operation, "phase1-peaplabel"),
        Rule::Form,
        "phase1_peaplabel must be empty, 0, or 1",
    )
    .into())
}

/// NM's certificate/key properties use `ay`, not D-Bus strings. URI references
/// are NUL-terminated; embedded NULs must not silently truncate the trust path.
pub(super) fn set_certificate_reference(
    section: &mut HashMap<String, OwnedVariant>,
    key: &str,
    value: Option<&str>,
    operation: ErrorOperation,
) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_empty() {
        section.remove(key);
        return Ok(());
    }
    if value.contains('\0') || !(value.starts_with("file://") || value.starts_with("pkcs11:")) {
        return Err(DomainError::validation(
            operation,
            enterprise_field(operation, key),
            Rule::Form,
            "certificate references must be a file:// or pkcs11: URI without embedded NULs",
        )
        .into());
    }
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    section.insert(key.to_string(), super::owned_value(bytes)?);
    Ok(())
}

/// Match upstream's private-profile CA-directory restriction (CVE-2026-19685)
/// before saving/activating settings. Never silently remove trust settings or
/// make a private profile public to get an activation through.
pub(super) fn validate_private_ca_paths(
    settings: &ConnectionSettings,
    operation: ErrorOperation,
) -> Result<()> {
    let private = settings
        .get("connection")
        .and_then(|section| section.get("permissions"))
        .and_then(|value| Vec::<String>::try_from(value.clone()).ok())
        .is_some_and(|permissions| !permissions.is_empty());
    if !private {
        return Ok(());
    }
    let Some(enterprise) = settings.get("802-1x") else {
        return Ok(());
    };
    for key in ["ca-path", "phase2-ca-path"] {
        if enterprise
            .get(key)
            .and_then(|value| String::try_from(value.clone()).ok())
            .is_some_and(|path| !path.is_empty())
        {
            // system-ca-certs only overrides these directories on NM builds
            // whose compiled-in CA store is a directory, not a bundle file.
            // Requiring explicit clears is portable and does not guess trust.
            // Whether a saved profile is private is no parameter of its update.
            let rule = match operation {
                ErrorOperation::ProfileOperation => Rule::Form,
                _ => Rule::Against {
                    other: field_name!("target.private"),
                },
            };
            return Err(DomainError::validation(operation, enterprise_field(operation, key), rule, format!(
                "802-1x.{key} is not supported for private connections; clear the CA directory and use ca-cert/phase2-ca-cert or system-ca-certs instead"
            )).into());
        }
    }
    Ok(())
}
