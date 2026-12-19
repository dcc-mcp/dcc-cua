use serde_json::{Map, Value, json};

use super::ComputerUseDriver;
use crate::contracts::{
    ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails, ComputerUseLaunchDiagnostic,
    ComputerUseLaunchFailureCategory, ComputerUseLaunchRequest, ComputerUseResult,
    MAX_LAUNCH_ARGUMENTS, MAX_LAUNCH_URLS,
};
use crate::sensitive_target_policy::validate_launch_application_identity;

fn launch_error(code: ComputerUseErrorCode, message: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(code, message).with_details(ComputerUseErrorDetails {
        launch: Some(ComputerUseLaunchDiagnostic {
            category: ComputerUseLaunchFailureCategory::RequestInvalid,
        }),
        ..Default::default()
    })
}

fn mark_launch_error(
    mut error: ComputerUseError,
    category: ComputerUseLaunchFailureCategory,
) -> ComputerUseError {
    let mut details = error
        .details
        .take()
        .map(|details| *details)
        .unwrap_or_default();
    details.launch = Some(ComputerUseLaunchDiagnostic { category });
    error.with_details(details)
}

pub(crate) fn diagnose_launch_error(error: ComputerUseError, desktop: &Value) -> ComputerUseError {
    if !crate::policy::launch_diagnostic_allowed(error.code) {
        return error;
    }
    let existing = error.details.as_ref().and_then(|details| details.launch);
    let category = existing
        .map(|diagnostic| diagnostic.category)
        .unwrap_or_else(|| crate::policy::launch_failure_category("", error.code));
    // Only generic backend failures may be refined by desktop readiness.
    // Request and application-resolution failures retain their specific cause.
    let category = if category == ComputerUseLaunchFailureCategory::ProcessStartFailed
        && matches!(
            error.code,
            ComputerUseErrorCode::InputFailed | ComputerUseErrorCode::BackendUnavailable
        )
        && desktop["input_ready"] == false
    {
        ComputerUseLaunchFailureCategory::NonInteractiveDesktop
    } else {
        category
    };
    mark_launch_error(error, category)
}

impl ComputerUseDriver {
    /// Launch one explicitly selected application through CUA's platform backend.
    pub async fn launch_app(&self, request: &ComputerUseLaunchRequest) -> ComputerUseResult<Value> {
        self.call_tool_value("launch_app", launch_arguments(request, None)?)
            .await
            .map_err(|error| {
                diagnose_launch_error(error, &crate::interactive_desktop::diagnostic())
            })
    }

    /// Launch an application under the CUA runtime session that will own its lifecycle.
    pub async fn launch_app_for_session(
        &self,
        request: &ComputerUseLaunchRequest,
        session_id: &str,
    ) -> ComputerUseResult<Value> {
        if session_id.trim().is_empty() {
            return Err(launch_error(
                ComputerUseErrorCode::InvalidAction,
                "launch session_id must not be empty",
            ));
        }
        let arguments = launch_arguments(request, Some(session_id))?;
        self.call_tool_value(
            "start_session",
            json!({"session": session_id, "capture_scope": "window"}),
        )
        .await
        .map_err(|error| diagnose_launch_error(error, &crate::interactive_desktop::diagnostic()))?;
        match self.call_tool_value("launch_app", arguments).await {
            Ok(result) => Ok(result),
            Err(error) => {
                let error = diagnose_launch_error(error, &crate::interactive_desktop::diagnostic());
                let _ = self.end_launch_session(session_id).await;
                Err(error)
            }
        }
    }

    /// End a launch-only runtime session that was not promoted to a window session.
    pub async fn end_launch_session(&self, session_id: &str) -> ComputerUseResult<Value> {
        if session_id.trim().is_empty() {
            return Err(launch_error(
                ComputerUseErrorCode::InvalidAction,
                "launch session_id must not be empty",
            ));
        }
        self.call_tool_value("end_session", json!({"session": session_id}))
            .await
    }
}

pub(crate) fn launch_arguments(
    request: &ComputerUseLaunchRequest,
    session_id: Option<&str>,
) -> ComputerUseResult<Value> {
    validate_launch_request(request)?;
    let mut arguments = serde_json::to_value(request)
        .map_err(|error| launch_error(ComputerUseErrorCode::InvalidAction, error.to_string()))?
        .as_object()
        .cloned()
        .unwrap_or_else(Map::new);
    // The public DCC request spans native platforms, but the SDK schemas do
    // not. Omit unsupported false defaults; never silently drop an opt-in.
    for (key, supported) in [
        (
            "creates_new_application_instance",
            cfg!(any(windows, target_os = "macos")),
        ),
        ("start_minimized", cfg!(windows)),
    ] {
        if !supported {
            if arguments.get(key).and_then(Value::as_bool) == Some(true) {
                return Err(launch_error(
                    ComputerUseErrorCode::InvalidAction,
                    format!("the native SDK does not support launch option {key} on this platform"),
                ));
            }
            arguments.remove(key);
        }
    }
    if let Some(session_id) = session_id {
        arguments.insert("session".into(), json!(session_id));
    }
    Ok(Value::Object(arguments))
}

pub(crate) fn validate_launch_request(request: &ComputerUseLaunchRequest) -> ComputerUseResult<()> {
    let selectors = [
        request.name.as_deref(),
        request.bundle_id.as_deref(),
        request.aumid.as_deref(),
        request.path.as_deref(),
        request.launch_path.as_deref(),
    ];
    let selector_count = selectors
        .iter()
        .flatten()
        .filter(|value| !value.trim().is_empty())
        .count();
    if selector_count > 1 || (selector_count == 0 && request.urls.is_empty()) {
        return Err(launch_error(
            ComputerUseErrorCode::InvalidAction,
            "launch requires one application selector or at least one URL",
        ));
    }
    let selected = selectors
        .into_iter()
        .flatten()
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default();
    if !selected.is_empty() {
        validate_launch_application_identity(selected).map_err(|error| {
            mark_launch_error(error, ComputerUseLaunchFailureCategory::RequestInvalid)
        })?;
    }
    if request.urls.len() > MAX_LAUNCH_URLS
        || request.additional_arguments.len() > MAX_LAUNCH_ARGUMENTS
    {
        return Err(launch_error(
            ComputerUseErrorCode::InvalidAction,
            "launch contains too many URLs or arguments",
        ));
    }
    if request.urls.iter().any(|url| {
        let url = url.trim().to_ascii_lowercase();
        url.len() > 4096
            || !matches!(
                url.as_str(),
                value if value.starts_with("https://")
                    || value.starts_with("http://")
                    || value.starts_with("com.epicgames.launcher://")
            )
    }) {
        return Err(launch_error(
            ComputerUseErrorCode::InvalidAction,
            "launch URLs must use http, https, or the Epic Games Launcher protocol",
        ));
    }
    Ok(())
}
