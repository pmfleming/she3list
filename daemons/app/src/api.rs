use std::sync::Arc;

use app_api::{
    methods::{Handler, Request},
    model::{
        ApplicationEnergyOverview, ApplicationPage, ApplicationResourceHistory, OperationResult,
    },
    params::{
        CatalogParams, EnergyOverviewParams, ExecuteParams, OperationStatusParams, QueryParams,
        ResourceHistoryParams, UpdateSettingsParams,
    },
    replies::{self, ErrorCode, Settings},
    software::Snapshot,
};
use serde_json::Value;
use shelllist_daemon_core::{
    CallError,
    persistence::{Choose, Persistence},
};
use store::NotDone;

use crate::service::{ApplicationService, OutcomeUnknown};

pub struct ApiService {
    applications: Arc<ApplicationService>,
}

impl ApiService {
    pub fn new(applications: Arc<ApplicationService>) -> Self {
        Self { applications }
    }

    pub async fn dispatch_owned(
        &self,
        method: &str,
        params: Value,
        owner: Option<String>,
    ) -> Value {
        let _permit = match self.applications.request_permit().await {
            Ok(permit) => permit,
            Err(error) => return replies::error(ErrorCode::DaemonUnavailable, error.to_string()),
        };
        tracing::debug!(%method, "app-api request started");
        let request = match Request::decode(method, params) {
            Ok(request) => request,
            Err(CallError::UnknownMethod) => return unsupported_method(method),
            Err(CallError::Params(error)) => {
                return replies::error(ErrorCode::ValidationError, error.to_string());
            }
        };
        match request.dispatch(self, owner).await {
            Ok(reply) => replies::success(reply),
            Err((code, message)) => replies::error(code, message),
        }
    }
}

pub(crate) fn unsupported_method(method: &str) -> Value {
    replies::error(
        ErrorCode::UnsupportedMethod,
        format!("Unsupported app-api method: {method}"),
    )
}

type ApiError = (ErrorCode, String);

impl Handler for ApiService {
    type Error = ApiError;

    async fn catalog(
        &self,
        params: CatalogParams,
        _owner: Option<String>,
    ) -> Result<Snapshot, ApiError> {
        self.applications
            .software_catalog(params.refresh)
            .await
            .map_err(|e| (ErrorCode::DaemonUnavailable, format!("{e:#}")))
    }

    async fn query(
        &self,
        params: QueryParams,
        _owner: Option<String>,
    ) -> Result<ApplicationPage, ApiError> {
        self.applications
            .query(params)
            .await
            .map_err(|error| (ErrorCode::DaemonUnavailable, error.to_string()))
    }

    async fn revision(&self, _params: Value, _owner: Option<String>) -> Result<u64, ApiError> {
        Ok(self.applications.revision().await)
    }

    async fn history(
        &self,
        params: ResourceHistoryParams,
        _owner: Option<String>,
    ) -> Result<ApplicationResourceHistory, ApiError> {
        self.applications
            .resource_history(params)
            .await
            .map_err(history_error)
    }

    async fn energy_overview(
        &self,
        params: EnergyOverviewParams,
        _owner: Option<String>,
    ) -> Result<ApplicationEnergyOverview, ApiError> {
        self.applications
            .energy_overview(params)
            .await
            .map_err(history_error)
    }

    async fn refresh(
        &self,
        params: QueryParams,
        owner: Option<String>,
    ) -> Result<ApplicationPage, ApiError> {
        self.applications.refresh().await;
        self.query(params, owner).await
    }

    async fn update_settings(
        &self,
        params: UpdateSettingsParams,
        _owner: Option<String>,
    ) -> Result<Settings, ApiError> {
        let target_id = params.target_id.clone();
        self.applications
            .update_settings(params)
            .await
            .map(|(settings, autostart)| Settings {
                autostart,
                target_id,
                category: settings.category_name().unwrap_or_default().into(),
                workspace_id: settings.workspace().map(|it| it.to_string()),
                new_workspace: settings.new_workspace,
            })
            .map_err(|error| {
                let code = if error.is::<OutcomeUnknown>() {
                    ErrorCode::OutcomeUnknown
                } else {
                    ErrorCode::ValidationError
                };
                (code, error.to_string())
            })
    }

    async fn persistence(
        &self,
        _params: Value,
        _owner: Option<String>,
    ) -> Result<Persistence, ApiError> {
        Ok(self.applications.persistence())
    }

    async fn choose_persistence(
        &self,
        params: Choose,
        _owner: Option<String>,
    ) -> Result<Persistence, ApiError> {
        self.applications
            .choose_persistence(params)
            .await
            .map_err(|error| {
                let code = match error {
                    NotDone::NotBroken | NotDone::Outdated | NotDone::AlreadyAsked => {
                        ErrorCode::StaleState
                    }
                    NotDone::NoSnapshot | NotDone::NotOffered => ErrorCode::ValidationError,
                    NotDone::StillBroken(_) => ErrorCode::OperationFailed,
                    NotDone::Unavailable(_) => ErrorCode::DaemonUnavailable,
                };
                (code, error.to_string())
            })
    }

    async fn operation_status(
        &self,
        params: OperationStatusParams,
        owner: Option<String>,
    ) -> Result<OperationResult, ApiError> {
        self.applications
            .operation_status_owned(&params.operation_id, owner.as_deref())
            .await
            .ok_or_else(|| {
                (
                    ErrorCode::RequestNotFound,
                    "Operation is unknown, expired, or belongs to another client".into(),
                )
            })
    }

    async fn execute(
        &self,
        params: ExecuteParams,
        owner: Option<String>,
    ) -> Result<OperationResult, ApiError> {
        self.applications
            .execute_owned(params, owner)
            .await
            .map_err(|error| {
                let code = if error.is::<crate::service::StaleState>() {
                    ErrorCode::StaleState
                } else {
                    ErrorCode::OperationFailed
                };
                (code, error.to_string())
            })
    }
}

fn history_error(error: anyhow::Error) -> ApiError {
    let code = if error.is::<crate::history::InvalidHistoryQuery>() {
        ErrorCode::ValidationError
    } else {
        ErrorCode::DaemonUnavailable
    };
    (code, format!("{error:#}"))
}
