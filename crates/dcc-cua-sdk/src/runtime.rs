use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dcc_cua_profiles::{ProfileCatalog, ProfileStore};
use dcc_cua_uia::launcher::{UiaWorkerReadiness, probe_worker_readiness};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ABI_MAJOR: u16 = 1;
pub const ABI_MINOR: u16 = 0;
pub const ABI_PATCH: u16 = 0;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateOptions {
    #[serde(default)]
    pub profile_store_root: Option<PathBuf>,
    #[serde(default)]
    pub parent_executable: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchProfileRequest {
    pub application_name: String,
    pub window_title: String,
    #[serde(default)]
    pub window_version: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProfileSummary {
    pub id: String,
    pub profile_version: String,
    pub source: String,
    pub surface_count: usize,
}

#[derive(Debug)]
pub struct SdkRuntime {
    pub(crate) tokio: tokio::runtime::Runtime,
    catalog: ProfileCatalog,
    parent_executable: Option<PathBuf>,
    shutdown: Arc<AtomicBool>,
}

impl SdkRuntime {
    pub fn create(options: CreateOptions) -> Result<Self, String> {
        let store = match options.profile_store_root {
            Some(root) => ProfileStore::open(root).map_err(|error| error.to_string())?,
            None => ProfileStore::open_default().map_err(|error| error.to_string())?,
        };
        let catalog = store.catalog();
        let parent_executable = options
            .parent_executable
            .or_else(|| std::env::current_exe().ok());
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("failed to initialize SDK Tokio runtime: {error}"))?;
        Ok(Self {
            tokio,
            catalog,
            parent_executable,
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn is_available(&self) -> bool {
        !self.shutdown.load(Ordering::SeqCst)
    }

    pub fn mark_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    pub fn uia_readiness(&self) -> Option<UiaWorkerReadiness> {
        self.parent_executable
            .as_deref()
            .map(probe_worker_readiness)
    }

    pub fn metadata_json(&self) -> Value {
        json!({
            "name": "dcc-cua-sdk",
            "version": env!("CARGO_PKG_VERSION"),
            "abi_version": {
                "major": ABI_MAJOR,
                "minor": ABI_MINOR,
                "patch": ABI_PATCH,
            },
            "target": {
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
            },
            "profile_count": self.catalog.profiles().len(),
            "windows_uiaccess_worker": self.uia_readiness(),
        })
    }

    pub fn list_profiles_json(&self) -> Value {
        let items: Vec<ProfileSummary> = self
            .catalog
            .profiles()
            .into_iter()
            .map(|(profile, source)| ProfileSummary {
                id: profile.id.clone(),
                profile_version: profile.profile_version.clone(),
                source: match source {
                    dcc_cua_profiles::ProfileSource::Builtin => "builtin".to_owned(),
                    dcc_cua_profiles::ProfileSource::User => "user".to_owned(),
                },
                surface_count: profile.surfaces.len(),
            })
            .collect();
        json!({ "profiles": items })
    }

    pub fn match_profile_json(&self, request: &MatchProfileRequest) -> Value {
        let matched = self.catalog.match_window(
            &request.application_name,
            &request.window_title,
            request.window_version.as_deref(),
        );
        serde_json::to_value(matched).unwrap_or_else(|_| json!({ "selected": null }))
    }

    pub fn dispatch_method(&self, method: &str, params_json: &str) -> Result<Value, String> {
        match method {
            "metadata" => Ok(self.metadata_json()),
            "list_profiles" => Ok(self.list_profiles_json()),
            "uia_readiness" => Ok(json!({ "windows_uiaccess_worker": self.uia_readiness() })),
            "match_profile" => {
                let request: MatchProfileRequest = serde_json::from_str(params_json)
                    .map_err(|error| format!("invalid match_profile params: {error}"))?;
                Ok(self.match_profile_json(&request))
            }
            other => Err(format!("unsupported SDK method `{other}`")),
        }
    }
}
