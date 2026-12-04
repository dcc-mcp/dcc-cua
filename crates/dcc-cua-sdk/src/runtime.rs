use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use dcc_cua_profiles::{ProfileCatalog, ProfileStore};
use dcc_cua_uia::integrity::{
    IntegrityProbe, evaluate_uipi_routing, query_current_process_integrity, query_process_integrity,
};
use dcc_cua_uia::launcher::{UiaWorkerReadiness, probe_worker_readiness};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UipiRoutingRequest {
    pub target_pid: u32,
}

#[derive(Debug, Serialize)]
pub struct ProfileSummary {
    pub id: String,
    pub profile_version: String,
    pub source: String,
    pub surface_count: usize,
}

/// Shared state accessed by async tasks without owning the Tokio runtime,
/// ensuring the runtime is only ever dropped on the host's destroy thread.
#[derive(Debug)]
pub struct SdkState {
    catalog: ProfileCatalog,
    parent_executable: Option<PathBuf>,
    shutdown: AtomicBool,
    in_flight: AtomicUsize,
    drained: Notify,
}

pub struct InFlightGuard {
    state: Arc<SdkState>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.state.in_flight.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.state.drained.notify_waiters();
        }
    }
}

#[derive(Debug)]
pub struct SdkRuntime {
    pub(crate) tokio: tokio::runtime::Runtime,
    pub(crate) state: Arc<SdkState>,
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
        let state = Arc::new(SdkState {
            catalog,
            parent_executable,
            shutdown: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            drained: Notify::new(),
        });
        Ok(Self { tokio, state })
    }
}

impl SdkState {
    pub fn is_available(&self) -> bool {
        !self.shutdown.load(Ordering::SeqCst)
    }

    pub fn mark_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    pub fn track_in_flight(self: &Arc<Self>) -> InFlightGuard {
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        InFlightGuard {
            state: Arc::clone(self),
        }
    }

    pub async fn wait_drained(&self) {
        loop {
            let notified = self.drained.notified();
            if self.in_flight.load(Ordering::Acquire) == 0 {
                return;
            }
            notified.await;
        }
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
            "metadata" => {
                validate_empty_object_params(params_json)?;
                Ok(self.metadata_json())
            }
            "list_profiles" => {
                validate_empty_object_params(params_json)?;
                Ok(self.list_profiles_json())
            }
            "uia_readiness" => {
                validate_empty_object_params(params_json)?;
                Ok(json!({ "windows_uiaccess_worker": self.uia_readiness() }))
            }
            "match_profile" => {
                let value: Value = serde_json::from_str(params_json)
                    .map_err(|error| format!("invalid match_profile params: {error}"))?;
                if !value.is_object() {
                    return Err("match_profile params must be a JSON object".to_owned());
                }
                let request: MatchProfileRequest = serde_json::from_value(value)
                    .map_err(|error| format!("invalid match_profile params: {error}"))?;
                Ok(self.match_profile_json(&request))
            }
            "uipi_routing" => {
                let value: Value = serde_json::from_str(params_json)
                    .map_err(|error| format!("invalid uipi_routing params: {error}"))?;
                if !value.is_object() {
                    return Err("uipi_routing params must be a JSON object".to_owned());
                }
                let request: UipiRoutingRequest = serde_json::from_value(value)
                    .map_err(|error| format!("invalid uipi_routing params: {error}"))?;
                Ok(self.uipi_routing_json(request.target_pid))
            }
            other => Err(format!("unsupported SDK method `{other}`")),
        }
    }

    pub fn uipi_routing_json(&self, target_pid: u32) -> Value {
        let current_probe = query_current_process_integrity();
        let target_probe = query_process_integrity(target_pid);
        let readiness = self.uia_readiness();
        let worker_ready = readiness
            .as_ref()
            .is_some_and(|item| item.ready_for_uiaccess);
        let decision = match current_probe {
            IntegrityProbe::Known(current_level) => {
                evaluate_uipi_routing(current_level, target_probe, worker_ready)
            }
            _ => dcc_cua_uia::integrity::UipiRoutingDecision::RefuseTargetUnavailable {
                reason: "current process integrity is unavailable on this platform".to_owned(),
            },
        };
        json!({
            "target_pid": target_pid,
            "current_integrity": current_probe,
            "target_integrity": target_probe,
            "worker_ready": worker_ready,
            "decision": decision,
        })
    }
}

fn validate_empty_object_params(params_json: &str) -> Result<(), String> {
    if params_json.trim().is_empty() {
        return Ok(());
    }
    let value: Value = serde_json::from_str(params_json)
        .map_err(|error| format!("invalid params JSON: {error}"))?;
    match value {
        Value::Object(map) if map.is_empty() => Ok(()),
        Value::Object(_) => Err("method accepts no parameters".to_owned()),
        _ => Err("params must be an empty JSON object".to_owned()),
    }
}
