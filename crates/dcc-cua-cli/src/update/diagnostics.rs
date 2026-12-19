//! Closed public diagnostics: never expose transport messages, URLs or headers.
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
pub(super) enum Request {
    ReleaseApi,
    LatestRelease,
    Archive,
    Checksum,
}

impl Request {
    fn name(self) -> &'static str {
        match self {
            Self::ReleaseApi => "release_api",
            Self::LatestRelease => "latest_release",
            Self::Archive => "release_archive",
            Self::Checksum => "release_checksum",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub(crate) struct UpdateFailure {
    code: &'static str,
    message: &'static str,
    request: Request,
    status: Option<u16>,
    version: Option<String>,
    asset: Option<String>,
    api_failure: Option<Box<UpdateFailure>>,
}

impl UpdateFailure {
    pub(super) fn new(request: Request, status: Option<u16>) -> Self {
        let (code, message) = match status {
            Some(404) if matches!(request, Request::Archive | Request::Checksum) => (
                "update_asset_missing",
                "The release is missing a required platform archive or SHA-256 sidecar. Retry after the release assets are published.",
            ),
            Some(403 | 429) if matches!(request, Request::ReleaseApi) => (
                "update_api_rate_limited",
                "GitHub release API access was rate limited or forbidden. Set GITHUB_TOKEN or GH_TOKEN, or retry later.",
            ),
            Some(_) => (
                "update_http_failed",
                "An update request returned an unexpected HTTP status.",
            ),
            None => (
                "update_network_failed",
                "An update request failed before a successful response was received.",
            ),
        };
        Self {
            code,
            message,
            request,
            status,
            version: None,
            asset: None,
            api_failure: None,
        }
    }

    pub(super) fn invalid_response(request: Request) -> Self {
        Self {
            code: "update_invalid_response",
            message: "The update service returned an invalid release response.",
            ..Self::new(request, None)
        }
    }

    pub(super) fn for_asset(mut self, version: &str, name: &str) -> Self {
        // Only a stable version and the exact current-platform asset names may
        // cross the public boundary, even when a caller supplies hostile data.
        if super::is_stable_release_version(version)
            && super::policy::parse_version(version).is_some_and(|version| version.build.is_empty())
        {
            let archive = super::release_archive_name(version, self_update::get_target());
            if name == archive || name == format!("{archive}.sha256") {
                self.version = Some(version.to_owned());
                self.asset = Some(name.to_owned());
            }
        }
        self
    }

    pub(super) fn with_api_failure(mut self, api: Self) -> Self {
        self.api_failure = Some(Box::new(api));
        self
    }

    pub(crate) fn public_value(&self) -> Value {
        let mut details = json!({"request": self.request.name()});
        if let Some(status) = self.status {
            details["http_status"] = json!(status);
        }
        if let Some(version) = &self.version {
            details["version"] = json!(version);
        }
        if let Some(asset) = &self.asset {
            details["asset"] = json!(asset);
        }
        if let Some(api) = &self.api_failure {
            details["api_failure"] = api.public_value()["error"].clone();
        }
        json!({"success": false, "error": {"code": self.code, "message": self.message, "details": details}})
    }
}

/// self_update 0.44 stores HTTP failures as text. Read only its fixed status
/// prefix and numeric status; never copy the remaining URL or response text.
pub(super) fn transport_failure(
    error: &self_update::errors::Error,
    request: Request,
) -> UpdateFailure {
    use self_update::errors::Error;
    let status = match error {
        Error::Network(message) => message.strip_prefix("api request failed with status: "),
        Error::Update(message) => message.strip_prefix("Download request failed with status: "),
        Error::Reqwest(error) => {
            return UpdateFailure::new(request, error.status().map(|s| s.as_u16()));
        }
        _ => None,
    }
    .and_then(|tail| tail.split_whitespace().next())
    .and_then(|status| status.parse::<u16>().ok())
    .filter(|status| (100..=599).contains(status));
    match error {
        Error::Config(_) | Error::Json(_) | Error::Release(_) => {
            UpdateFailure::invalid_response(request)
        }
        _ => UpdateFailure::new(request, status),
    }
}
