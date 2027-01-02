//! What went wrong, for the journal and the terminal, and what of it a caller is told.
//!
//! Inside the daemon an error has a sentence, a code and whatever is known beside them. On the
//! socket it is a [`Refused`]: [`refused`] and [`ErrorReport::failure`] are the only ways there,
//! and nothing of the sentence goes along.
use std::borrow::Cow;
use std::fmt;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use anyhow::Error;
use nm_api::model::TypedReason;
use nm_api::refusals::Failure;
pub(crate) use nm_api::refusals::Problem;
use shelllist_daemon_core::socket::Refused;
pub(crate) use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use shelllist_daemon_tokio::frames::new_ticket;

use crate::model::ConnectFailureReason;

/// A type with nothing but names, each with its word for the journal and the terminal.
macro_rules! words {
    ($($(#[$meta:meta])* $name:ident { $($(#[$note:meta])* $variant:ident = $word:literal),+ $(,)? })+) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub(crate) enum $name { $($(#[$note])* $variant),+ }
        impl $name {
            pub(crate) const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.pad(self.as_str())
            }
        }
    )+};
}

words! {
    ErrorCode {
        ValidationError = "validation-error",
        NetworkmanagerUnavailable = "networkmanager-unavailable",
        /// What the caller saw is out of date: read again and repeat.
        Conflict = "conflict",
        AuthorizationRequired = "authorization-required",
        NotFound = "not-found",
        Timeout = "timeout",

        Cancelled = "cancelled",
        SecretRequired = "secret-required",
        WrongPassword = "wrong-password",
        PasswordUnavailable = "password-unavailable",
        UnsupportedAuth = "unsupported-auth",
        DhcpFailed = "dhcp-failed",
        ActivationFailed = "activation-failed",
        SubprocessFailed = "subprocess-failed",
        InternalError = "internal-error",
        Unknown = "unknown",
    }

    /// What the daemon was doing.
    ErrorOperation {
        Initialize = "initialize",

        ConnectSystemBus = "connect-system-bus",
        CreateDbusProxy = "create-dbus-proxy",
        Status = "status",
        Connectivity = "connectivity",
        Discovery = "discovery",
        Logs = "logs",
        Inventory = "inventory",
        Statistics = "statistics",
        HotspotOperation = "hotspot-operation",
        VpnOperation = "vpn-operation",
        QrOperation = "qr-operation",
        Networks = "networks",
        BandOperation = "band-operation",
        Scan = "scan",
        Connect = "connect",
        Disconnect = "disconnect",
        ProfileOperation = "profile-operation",

    }

    /// Who said no.
    ErrorSource {
        Validation = "validation",
        Dbus = "dbus",
        Io = "io",
        Subprocess = "subprocess",
        NetworkManager = "network-manager",
        Cancellation = "cancellation",
        Internal = "internal",
    }
}

/// What is known beside the sentence, each with its name. Never a secret.
pub(crate) type Details = Vec<(Cow<'static, str>, String)>;

/// Recover runtime bookkeeping after a worker panic, retaining the diagnostic.
pub(crate) fn recover_lock<'a, T>(mutex: &'a Mutex<T>, name: &str) -> MutexGuard<'a, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::error!(resource = name, "recovering poisoned daemon runtime lock");
            poisoned.into_inner()
        }
    }
}

pub(crate) struct ErrorChain<'a, E: ?Sized>(&'a E);

impl<E> fmt::Display for ErrorChain<'_, E>
where
    E: fmt::Display + ?Sized,
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:#}", self.0)
    }
}

pub(crate) fn err_chain<E>(error: &E) -> ErrorChain<'_, E>
where
    E: fmt::Display + ?Sized,
{
    ErrorChain(error)
}

pub(crate) fn cancellation_requested(cancellation: Option<&AtomicBool>) -> bool {
    cancellation.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

pub(crate) fn check_cancellation(
    cancellation: Option<&AtomicBool>,
    operation: ErrorOperation,
    message: &str,
) -> anyhow::Result<()> {
    if cancellation_requested(cancellation) {
        Err(DomainError::cancelled_operation(operation, message).into())
    } else {
        Ok(())
    }
}

pub(crate) fn best_effort<T>(
    context: impl fmt::Display,
    operation: impl FnOnce() -> anyhow::Result<T>,
) -> Option<T> {
    match operation() {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(error = %err_chain(&error), "{context}");
            None
        }
    }
}

/// The code for a connect that failed, and back.
pub(crate) trait ErrorCodeExt {
    fn of(reason: ConnectFailureReason) -> Self;
    fn connect_reason(self) -> Option<ConnectFailureReason>;
}

impl ErrorCodeExt for ErrorCode {
    fn of(reason: ConnectFailureReason) -> Self {
        match reason {
            ConnectFailureReason::SecretRequired => Self::SecretRequired,
            ConnectFailureReason::WrongPassword => Self::WrongPassword,
            ConnectFailureReason::PasswordUnavailable => Self::PasswordUnavailable,
            ConnectFailureReason::AuthorizationRequired => Self::AuthorizationRequired,
            ConnectFailureReason::UnsupportedAuth => Self::UnsupportedAuth,
            ConnectFailureReason::ValidationError => Self::ValidationError,
            ConnectFailureReason::NotFound => Self::NotFound,
            ConnectFailureReason::Timeout => Self::Timeout,
            ConnectFailureReason::DhcpFailed => Self::DhcpFailed,
            ConnectFailureReason::ActivationFailed => Self::ActivationFailed,
            ConnectFailureReason::Unknown => Self::Unknown,
        }
    }

    fn connect_reason(self) -> Option<ConnectFailureReason> {
        Some(match self {
            Self::ValidationError => ConnectFailureReason::ValidationError,
            Self::AuthorizationRequired => ConnectFailureReason::AuthorizationRequired,
            Self::NotFound => ConnectFailureReason::NotFound,
            Self::Timeout => ConnectFailureReason::Timeout,
            Self::Cancelled | Self::ActivationFailed | Self::SubprocessFailed => {
                ConnectFailureReason::ActivationFailed
            }
            Self::SecretRequired => ConnectFailureReason::SecretRequired,
            Self::WrongPassword => ConnectFailureReason::WrongPassword,
            Self::PasswordUnavailable => ConnectFailureReason::PasswordUnavailable,
            Self::UnsupportedAuth => ConnectFailureReason::UnsupportedAuth,
            Self::DhcpFailed => ConnectFailureReason::DhcpFailed,
            Self::Conflict
            | Self::NetworkmanagerUnavailable
            | Self::InternalError
            | Self::Unknown => return None,
        })
    }
}

#[derive(Debug)]
pub(crate) struct DomainError {
    source_kind: ErrorSource,
    code: ErrorCode,
    operation: ErrorOperation,
    message: String,
    details: Details,
    /// What a caller is told, where the code alone does not say it.
    refused: Option<Refused<Problem>>,
    /// What NetworkManager gave as the reason.
    reason: Option<TypedReason>,
    cause: Option<Error>,
}

impl DomainError {
    pub(crate) fn new(
        code: ErrorCode,
        operation: ErrorOperation,
        source_kind: ErrorSource,
        message: impl Into<String>,
    ) -> Self {
        Self {
            source_kind,
            code,
            operation,
            message: message.into(),
            details: Details::new(),
            refused: None,
            reason: None,
            cause: None,
        }
    }

    pub(crate) fn with_detail(
        mut self,
        key: impl Into<Cow<'static, str>>,
        value: impl fmt::Display,
    ) -> Self {
        self.details.push((key.into(), value.to_string()));
        self
    }

    /// What a caller is told of it, when the code alone would say less.
    pub(crate) fn said(self, problem: Problem) -> Self {
        self.refusing(Refused::Said(problem))
    }

    pub(crate) fn refusing(mut self, refused: Refused<Problem>) -> Self {
        self.refused = Some(refused);
        self
    }

    pub(crate) fn with_reason(mut self, reason: TypedReason) -> Self {
        self.reason = Some(reason);
        self
    }

    pub(crate) fn with_cause(mut self, cause: Error) -> Self {
        self.cause = Some(cause);
        self
    }

    /// A parameter that breaks a rule. The sentence is for the journal and the terminal.
    pub(crate) fn validation(
        operation: ErrorOperation,
        field: FieldName,
        rule: Rule,
        error: impl fmt::Display,
    ) -> Self {
        let code = ErrorCode::ValidationError;
        let mut error = Self::new(code, operation, ErrorSource::Validation, error.to_string());
        error.refused = Some(Refused::Invalid { field, rule });
        error
    }

    /// A request that is well formed and cannot be done as things are.
    pub(crate) fn impossible(
        operation: ErrorOperation,
        problem: Problem,
        message: impl Into<String>,
    ) -> Self {
        let code = ErrorCode::ValidationError;
        Self::new(code, operation, ErrorSource::Validation, message).said(problem)
    }

    pub(crate) fn connect(reason: ConnectFailureReason, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::of(reason),
            ErrorOperation::Connect,
            ErrorSource::NetworkManager,
            message,
        )
    }

    pub(crate) fn connect_from_error(
        reason: ConnectFailureReason,
        message: impl Into<String>,
        cause: Error,
    ) -> Self {
        let report = ErrorReport::from_error(&cause, ErrorOperation::Connect);
        let mut error = Self::new(
            ErrorCode::of(reason),
            ErrorOperation::Connect,
            report.source,
            message,
        );
        // It says more than the code, as long as it is about the same.
        error.refused = report.refused.filter(|_| report.code == error.code);
        error.details = report.details;
        error.reason = report.reason;
        error.cause = Some(cause);
        error
    }

    pub(crate) fn internal(operation: ErrorOperation, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::InternalError,
            operation,
            ErrorSource::Internal,
            message,
        )
    }

    pub(crate) fn cancelled(message: impl Into<String>) -> Self {
        Self::cancelled_operation(ErrorOperation::Connect, message)
    }

    pub(crate) fn cancelled_operation(
        operation: ErrorOperation,
        message: impl Into<String>,
    ) -> Self {
        Self::new(
            ErrorCode::Cancelled,
            operation,
            ErrorSource::Cancellation,
            message,
        )
    }

    pub(crate) fn timeout(operation: ErrorOperation, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::Timeout,
            operation,
            ErrorSource::NetworkManager,
            message,
        )
    }

    /// The caller's view of a resource is stale; reload and retry.
    pub(crate) fn conflict(operation: ErrorOperation, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::Conflict,
            operation,
            ErrorSource::Validation,
            message,
        )
    }

    pub(crate) fn not_found(operation: ErrorOperation, message: impl Into<String>) -> Self {
        Self::new(
            ErrorCode::NotFound,
            operation,
            ErrorSource::NetworkManager,
            message,
        )
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for DomainError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause.as_ref().map(|cause| cause.as_ref())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ErrorReport {
    pub(crate) code: ErrorCode,
    pub(crate) operation: ErrorOperation,
    pub(crate) source: ErrorSource,
    pub(crate) message: String,
    pub(crate) details: Details,
    refused: Option<Refused<Problem>>,
    reason: Option<TypedReason>,
}

impl ErrorReport {
    pub(crate) fn from_error(error: &Error, fallback_operation: ErrorOperation) -> Self {
        if let Some(domain) = find_domain_error(error) {
            return Self {
                code: domain.code,
                operation: domain.operation,
                source: domain.source_kind,
                message: domain.message.clone(),
                details: domain.details.clone(),
                refused: domain.refused.clone(),
                reason: domain.reason.clone(),
            };
        }

        let (code, source) = classify_concrete_source(error, fallback_operation);
        Self {
            code,
            operation: fallback_operation,
            source,
            message: format!("{error:#}"),
            details: concrete_source_details(error),
            refused: None,
            reason: None,
        }
    }

    pub(crate) fn detail(&self, name: &str) -> Option<&str> {
        let found = self.details.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }

    /// The parameter that broke a rule.
    #[cfg(test)]
    pub(crate) fn field(&self) -> Option<&str> {
        match self.refused.as_ref()? {
            Refused::Invalid { field, .. } => Some(field.as_str()),
            _ => None,
        }
    }

    /// One with a code alone.
    #[cfg(test)]
    pub(crate) fn of_code(code: ErrorCode, operation: ErrorOperation) -> Self {
        let error = DomainError::new(code, operation, ErrorSource::NetworkManager, "made up");
        Self::from_error(&error.into(), operation)
    }

    /// Why the operation failed, for whoever began it. The journal gets the sentence.
    pub(crate) fn failure(&self) -> Failure {
        Failure {
            why: self.why(),
            reason: self.reason.clone(),
        }
    }

    fn why(&self) -> Refused<Problem> {
        let why = self.refused.clone().or_else(|| refused_by_code(self.code));
        let (code, operation, source) = (self.code, self.operation, self.source);
        let Some(why) = why else {
            let ticket = new_ticket();
            tracing::error!(ticket, %code, %operation, %source, details = ?self.details,
                error = %self.message, "the daemon failed");
            return Refused::Failed { ticket };
        };
        // An object that has gone, or something that this NetworkManager does not have at all.
        // The second is for who reads the log, and the name does not tell which it is.
        if self
            .detail("dbus_error_name")
            .is_some_and(dbus_name_is_gone)
        {
            tracing::warn!(%code, %operation, %source, details = ?self.details,
                error = %self.message, "NetworkManager has no such object or method");
        } else {
            tracing::debug!(%code, %operation, %source, details = ?self.details,
                error = %self.message, "refused");
        }
        why
    }
}

/// What a code alone says to a caller. `None`: the daemon, or a program that it ran, failed.
fn refused_by_code(code: ErrorCode) -> Option<Refused<Problem>> {
    let problem = match code {
        ErrorCode::NetworkmanagerUnavailable => Problem::NoNetworkManager,
        ErrorCode::Conflict => Problem::Changed,
        ErrorCode::AuthorizationRequired => Problem::NotAllowed,
        ErrorCode::NotFound => Problem::NotFound,
        ErrorCode::Timeout => Problem::TimedOut,

        ErrorCode::Cancelled => Problem::Cancelled,
        ErrorCode::SecretRequired => Problem::SecretRequired,
        ErrorCode::WrongPassword => Problem::WrongPassword,
        ErrorCode::PasswordUnavailable => Problem::SecretUnavailable,
        ErrorCode::UnsupportedAuth => Problem::AuthNotSupported,
        ErrorCode::DhcpFailed => Problem::NoAddress,
        ErrorCode::ActivationFailed => Problem::NotActivated,
        ErrorCode::ValidationError
        | ErrorCode::SubprocessFailed
        | ErrorCode::InternalError
        | ErrorCode::Unknown => return None,
    };
    Some(Refused::Said(problem))
}

/// What to answer when a method ends with this error.
pub(crate) fn refused(operation: ErrorOperation, error: &Error) -> Refused<Problem> {
    ErrorReport::from_error(error, operation).why()
}

pub(crate) fn find_domain_error(error: &Error) -> Option<&DomainError> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<DomainError>())
}

pub(crate) fn ensure_domain(operation: ErrorOperation, error: Error) -> Error {
    if find_domain_error(&error).is_some() {
        return error;
    }
    let message = format!("{error:#}");
    let (code, source_kind) = classify_concrete_source(&error, operation);
    let mut domain = DomainError::new(code, operation, source_kind, message);
    domain.details = concrete_source_details(&error);
    domain.with_cause(error).into()
}

pub(crate) fn operation_result<T>(
    operation: ErrorOperation,
    result: anyhow::Result<T>,
) -> anyhow::Result<T> {
    result.map_err(|error| ensure_domain(operation, error))
}

fn classify_concrete_source(error: &Error, operation: ErrorOperation) -> (ErrorCode, ErrorSource) {
    if let Some(classification) = classify_zbus_source(error, operation) {
        return classification;
    }
    if let Some(classification) = classify_io_source(error) {
        return classification;
    }
    (ErrorCode::InternalError, ErrorSource::Internal)
}

fn classify_zbus_source(
    error: &Error,
    operation: ErrorOperation,
) -> Option<(ErrorCode, ErrorSource)> {
    let error = dbus_cause(error)?;
    if crate::sync_dbus::is_no_runtime(&error) {
        return Some((ErrorCode::InternalError, ErrorSource::Internal));
    }
    Some((zbus_error_code(&error, operation), ErrorSource::Dbus))
}

/// What D-Bus said. Setting a property and asking the bus itself give the narrower of the two
/// types of errors.
fn dbus_cause(error: &Error) -> Option<Cow<'_, zbus::Error>> {
    let wide = find_cause::<zbus::Error>(error).map(Cow::Borrowed);
    wide.or_else(|| {
        let narrow = find_cause::<zbus::fdo::Error>(error)?;
        Some(Cow::Owned(narrow.clone().into()))
    })
}

pub(crate) fn is_from_dbus(error: &Error) -> bool {
    dbus_cause(error).is_some()
}

fn classify_io_source(error: &Error) -> Option<(ErrorCode, ErrorSource)> {
    let error = find_cause::<io::Error>(error)?;
    let code = if error.kind() == io::ErrorKind::TimedOut {
        ErrorCode::Timeout
    } else {
        ErrorCode::InternalError
    };
    Some((code, ErrorSource::Io))
}

fn find_cause<E>(error: &Error) -> Option<&E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    error.chain().find_map(|cause| cause.downcast_ref::<E>())
}

fn concrete_source_details(error: &Error) -> Details {
    if let Some(error) = dbus_cause(error) {
        return zbus_source_details(&error);
    }
    if let Some(error) = find_cause::<io::Error>(error) {
        return io_source_details(error);
    }
    Details::new()
}

fn zbus_source_details(error: &zbus::Error) -> Details {
    if let Some(name) = dbus_error_name(error) {
        return vec![("dbus_error_name".into(), name)];
    }
    match error {
        zbus::Error::InputOutput(error) => io_source_details(error),
        _ => vec![("dbus_error_kind".into(), format!("{error:?}"))],
    }
}

/// The name of a D-Bus error reply. zbus 6 reports the names that `fdo::Error`
/// defines (AccessDenied, ServiceUnknown, UnknownObject, ...) as `Error::FDO`;
/// every other domain, NetworkManager's included, still as `MethodError`.
fn dbus_error_name(error: &zbus::Error) -> Option<String> {
    match error {
        zbus::Error::MethodError(name, _, _) => Some(name.to_string()),
        zbus::Error::FDO(error) => Some(zbus::DBusError::name(error.as_ref()).to_string()),
        _ => None,
    }
}

fn io_source_details(error: &io::Error) -> Details {
    let mut details: Details = vec![("io_kind".into(), format!("{:?}", error.kind()))];
    if let Some(code) = error.raw_os_error() {
        details.push(("os_error".into(), code.to_string()));
    }
    details
}

fn zbus_error_code(error: &zbus::Error, operation: ErrorOperation) -> ErrorCode {
    let name = dbus_error_name(error);
    let name = name.as_deref();
    match error {
        _ if name.is_some_and(dbus_name_is_authorization) => ErrorCode::AuthorizationRequired,
        // Everything that these ask is asked of NetworkManager.
        _ if name.is_some_and(dbus_name_is_absence) && networkmanager_operation(operation) => {
            ErrorCode::NetworkmanagerUnavailable
        }
        _ if networkmanager_is_stopping(error) && networkmanager_operation(operation) => {
            ErrorCode::NetworkmanagerUnavailable
        }
        _ if name.is_some_and(dbus_name_is_absent_service) => ErrorCode::NotFound,
        _ if name.is_some_and(dbus_name_is_not_found) => ErrorCode::NotFound,
        _ if name.is_some_and(dbus_name_is_gone) && networkmanager_operation(operation) => {
            ErrorCode::NotFound
        }
        // NetworkManager stopped answering: the same transient condition as it
        // being absent, not an operation deadline that a caller may retry into.
        zbus::Error::InputOutput(error)
            if crate::sync_dbus::is_no_reply(error) && networkmanager_operation(operation) =>
        {
            ErrorCode::NetworkmanagerUnavailable
        }
        zbus::Error::InputOutput(error) if error.kind() == io::ErrorKind::TimedOut => {
            ErrorCode::Timeout
        }
        zbus::Error::Unsupported if operation == ErrorOperation::Connect => {
            ErrorCode::UnsupportedAuth
        }
        // Nobody has answered: the connection to the bus broke, or there was none.
        zbus::Error::InputOutput(_)
        | zbus::Error::Connection(..)
        | zbus::Error::Handshake(_)
        | zbus::Error::Address(_)
            if networkmanager_operation(operation) =>
        {
            ErrorCode::NetworkmanagerUnavailable
        }
        // NetworkManager is there and says no, with a name that is in none of the lists, or says
        // what cannot be read. That is not for the person to wait for, and the log has it.
        _ => ErrorCode::InternalError,
    }
}

/// Whether what it asks of the bus is asked of NetworkManager. A new one has to say so here.
fn networkmanager_operation(operation: ErrorOperation) -> bool {
    match operation {
        ErrorOperation::ConnectSystemBus
        | ErrorOperation::CreateDbusProxy
        | ErrorOperation::Status
        | ErrorOperation::Connectivity
        | ErrorOperation::Inventory
        | ErrorOperation::Statistics
        | ErrorOperation::HotspotOperation
        | ErrorOperation::VpnOperation
        | ErrorOperation::QrOperation
        | ErrorOperation::Networks
        | ErrorOperation::BandOperation
        | ErrorOperation::Scan
        | ErrorOperation::Connect
        | ErrorOperation::Disconnect
        | ErrorOperation::ProfileOperation => true,
        // The bus itself, systemd-resolved, the journal.
        ErrorOperation::Initialize | ErrorOperation::Discovery | ErrorOperation::Logs => false,
    }
}

fn dbus_name_is_authorization(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.NetworkManager.Settings.PermissionDenied"
            | "org.freedesktop.NetworkManager.PermissionDenied"
            | "org.freedesktop.DBus.Error.AccessDenied"
            | "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
            | "org.freedesktop.PolicyKit1.Error.Failed"
    )
}

/// Whether nobody has the name that was asked, and nobody could be started to have it.
pub(crate) fn service_is_absent(error: &zbus::Error) -> bool {
    dbus_error_name(error).is_some_and(|name| dbus_name_is_no_service(&name))
}

fn dbus_name_is_no_service(name: &str) -> bool {
    dbus_name_is_absent_service(name)
        // The bus asked systemd to start it: there is no such unit, or it did not start.
        || name.starts_with("org.freedesktop.systemd1.")
        || name.starts_with("org.freedesktop.DBus.Error.Spawn.")
}

/// What the bus says in the place of a service that is not there or does not answer. The
/// service itself has other names for what it does not do.
fn dbus_name_is_absence(name: &str) -> bool {
    dbus_name_is_no_service(name)
        || matches!(
            name,
            // It went before it had answered.
            "org.freedesktop.DBus.Error.NoReply"
                | "org.freedesktop.DBus.Error.Timeout"
                // It was to be started, and did not come in time.
                | "org.freedesktop.DBus.Error.TimedOut"
                // The bus itself has gone.
                | "org.freedesktop.DBus.Error.Disconnected"
                | "org.freedesktop.DBus.Error.NoServer"
        )
}

/// Until it has gone, NetworkManager answers every method with this. The name alone is one that
/// it has for anything else as well. What its properties are it still says, and to set one it has
/// another no, see [`takes_no_property`].
fn networkmanager_is_stopping(error: &zbus::Error) -> bool {
    let zbus::Error::FDO(error) = error else {
        return false;
    };
    matches!(&**error, zbus::fdo::Error::Failed(text) if text == "NetworkManager is exiting")
}

/// What NetworkManager answers to every change of a property once it is stopping. By itself this
/// does not prove it.
pub(crate) fn takes_no_property(error: &zbus::fdo::Error) -> bool {
    matches!(error, zbus::fdo::Error::AuthFailed(text)
        if text.starts_with("Cannot authenticate setting property "))
}

/// Whether NetworkManager is not there, or says that it is about to go.
pub(crate) fn networkmanager_is_away(error: &zbus::Error) -> bool {
    zbus_error_code(error, ErrorOperation::Status) == ErrorCode::NetworkmanagerUnavailable
}

fn dbus_name_is_absent_service(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.NameHasNoOwner" | "org.freedesktop.DBus.Error.ServiceUnknown"
    )
}

/// NetworkManager says this of an object that has gone: GLib has its "Object does not exist at
/// path" under the first name.
fn dbus_name_is_gone(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.UnknownMethod" | "org.freedesktop.DBus.Error.UnknownInterface"
    )
}

/// Whether what was asked is no longer there. Every other error says nothing of that.
pub(crate) fn is_gone(error: &zbus::Error) -> bool {
    dbus_error_name(error)
        .is_some_and(|name| dbus_name_is_gone(&name) || dbus_name_is_not_found(&name))
}

/// What NetworkManager answers when it is asked to end a connection that has ended already.
pub(crate) fn had_ended(error: &zbus::Error) -> bool {
    dbus_error_name(error).as_deref() == Some("org.freedesktop.NetworkManager.ConnectionNotActive")
}

/// Each of these can only be a thing that has gone, so there is nothing to warn of.
fn dbus_name_is_not_found(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.NetworkManager.UnknownConnection"
            | "org.freedesktop.NetworkManager.UnknownDevice"
    )
}

#[cfg(test)]
mod tests {
    use super::{
        DomainError, ErrorCode, ErrorOperation, ErrorReport, ErrorSource, Refused, Rule,
        ensure_domain, field_name,
    };
    #[test]
    fn reports_preserve_typed_errors_and_classify_sources_in_operation_context() {
        let cases: [(ErrorOperation, anyhow::Error, ErrorCode, ErrorSource); 5] = [
            (
                ErrorOperation::Connect,
                DomainError::validation(
                    ErrorOperation::Connect,
                    field_name!("target"),
                    Rule::Missing,
                    "missing field `target`",
                )
                .with_detail("field", "target")
                .into(),
                ErrorCode::ValidationError,
                ErrorSource::Validation,
            ),
            (
                ErrorOperation::Networks,
                std::io::Error::new(std::io::ErrorKind::TimedOut, "arbitrary").into(),
                ErrorCode::Timeout,
                ErrorSource::Io,
            ),
            (
                ErrorOperation::Status,
                zbus::Error::from(std::io::Error::other("arbitrary")).into(),
                ErrorCode::NetworkmanagerUnavailable,
                ErrorSource::Dbus,
            ),
            // So zbus calls a message that it cannot read.
            (
                ErrorOperation::Status,
                zbus::Error::Failure("arbitrary".into()).into(),
                ErrorCode::InternalError,
                ErrorSource::Dbus,
            ),
            (
                ErrorOperation::Logs,
                zbus::Error::Failure("NetworkManager D-Bus timeout".into()).into(),
                ErrorCode::InternalError,
                ErrorSource::Dbus,
            ),
        ];
        for (operation, error, code, source) in cases {
            let report = ErrorReport::from_error(
                &ensure_domain(operation, error),
                ErrorOperation::Initialize,
            );
            assert_eq!(report.code, code, "{operation:?}");
            assert_eq!(report.operation, operation);
            assert_eq!(report.source, source);
            if operation == ErrorOperation::Connect {
                assert_eq!(report.detail("field"), Some("target"));
                let field = field_name!("target");
                let rule = Rule::Missing;
                assert_eq!(report.failure().why, Refused::Invalid { field, rule });
            }
        }
    }

    #[test]
    fn what_the_daemon_failed_at_has_a_ticket_and_none_of_its_sentence() {
        let error = anyhow::anyhow!("the passphrase is swordfish");
        let told = super::refused(ErrorOperation::Status, &error);
        assert!(matches!(told, Refused::Failed { .. }), "{told:?}");
        assert!(!format!("{told:?}").contains("swordfish"));
        // A program that ended badly is the daemon's own trouble as well.
        let code = ErrorCode::SubprocessFailed;
        let error = DomainError::new(code, ErrorOperation::Logs, ErrorSource::Subprocess, "no");
        let told = super::refused(ErrorOperation::Status, &error.into());
        assert!(matches!(told, Refused::Failed { .. }), "{told:?}");
    }

    #[test]
    fn a_connection_built_off_the_runtime_is_an_internal_error() {
        // No Tokio runtime on this test thread; build fails before any I/O.
        let error = crate::sync_dbus::connection::Builder::system()
            .build()
            .map(drop)
            .unwrap_err();
        assert!(crate::sync_dbus::is_no_runtime(&error));
        for operation in [ErrorOperation::Connect, ErrorOperation::Status] {
            let report = ErrorReport::from_error(
                &ensure_domain(operation, error.clone().into()),
                ErrorOperation::Initialize,
            );
            assert_eq!(report.code, ErrorCode::InternalError, "{operation:?}");
            assert_eq!(report.source, ErrorSource::Internal, "{operation:?}");
        }
    }

    #[test]
    fn fdo_named_error_replies_keep_their_dbus_classification() {
        // zbus 6 delivers these replies as Error::FDO instead of MethodError.
        use zbus::fdo::Error as Fdo;
        for (error, code, name) in [
            (
                Fdo::AccessDenied("denied".into()),
                ErrorCode::AuthorizationRequired,
                "org.freedesktop.DBus.Error.AccessDenied",
            ),
            (
                Fdo::ServiceUnknown("absent".into()),
                ErrorCode::NetworkmanagerUnavailable,
                "org.freedesktop.DBus.Error.ServiceUnknown",
            ),
            (
                Fdo::UnknownObject("gone".into()),
                ErrorCode::NotFound,
                "org.freedesktop.DBus.Error.UnknownObject",
            ),
        ] {
            // Setting a property gives it bare.
            let wide = zbus::Error::FDO(Box::new(error.clone()));
            for error in [anyhow::Error::from(wide), error.into()] {
                let report = ErrorReport::from_error(
                    &ensure_domain(ErrorOperation::Status, error),
                    ErrorOperation::Initialize,
                );
                assert_eq!(report.code, code, "{name}");
                assert_eq!(report.source, ErrorSource::Dbus);
                assert_eq!(report.detail("dbus_error_name"), Some(name));
            }
        }
    }
}
