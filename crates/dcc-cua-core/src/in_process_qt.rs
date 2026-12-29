//! Constructor-owned in-process Qt capture hook registry and lifecycle boundary.
//!
//! Adapters inside a DCC process register an explicit target binding,
//! document generation, readiness state, bounded command queue policy, and
//! discovered widget table without writing startup scripts (`456.py` / `123.py`)
//! into user directories. Dropping or disconnecting the hook handle removes all
//! callbacks and cancels every queued command deterministically.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dcc_cua_protocol::frame_quality::{CaptureMode, FrameAssessment, assess_bgra};
use dcc_cua_protocol::in_process_qt::{
    InProcessQtCapability, InProcessQtCaptureReceipt, InProcessQtCaptureRequest,
    InProcessQtCommandStatus, InProcessQtFailure, InProcessQtQueuePolicy, InProcessQtReadiness,
    InProcessQtTargetBinding, MAX_OBJECT_NAME_CHARS, MAX_QT_COMMAND_LIFETIME_MS,
    MAX_WIDGET_PATH_CHARS, QtWidgetIdentity,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

use crate::capture_diagnostics::{assess_frame_quality, prepare_exact_frame_with_mode};
use crate::contracts::{
    ComputerUseError, ComputerUseErrorCode, ComputerUseErrorDetails, ComputerUseErrorPhase,
    ComputerUseInputState, ComputerUseResult, FramePurpose,
};

pub const DEFAULT_QT_CAPTURE_DEADLINE_MS: u64 = 5_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QtWidgetDescriptor {
    pub identity: QtWidgetIdentity,
    /// Widget bounding box `[x, y, width, height]` in Qt device/local coordinates.
    pub geometry: [i32; 4],
    pub visible: bool,
    pub enabled: bool,
}

impl QtWidgetDescriptor {
    pub fn validate(&self) -> ComputerUseResult<()> {
        self.identity.validate().map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
        })?;
        if self.geometry[2] <= 0 || self.geometry[3] <= 0 {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "Qt widget descriptor must have positive width and height",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InProcessQtWidgetSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_widget_generation: Option<u64>,
}

impl InProcessQtWidgetSelector {
    pub fn validate(&self) -> ComputerUseResult<()> {
        let has_path = self.widget_path.as_deref().is_some_and(|v| !v.is_empty());
        let has_name = self.object_name.as_deref().is_some_and(|v| !v.is_empty());
        if !has_path && !has_name {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "in_process_qt capture requires widget_path or object_name",
            ));
        }
        if let Some(path) = &self.widget_path
            && (path.is_empty()
                || path.chars().count() > MAX_WIDGET_PATH_CHARS
                || path.contains('\0'))
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "in_process_qt widget_path is empty or invalid",
            ));
        }
        if let Some(name) = &self.object_name
            && (name.is_empty()
                || name.chars().count() > MAX_OBJECT_NAME_CHARS
                || name.contains('\0'))
        {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "in_process_qt object_name is empty or invalid",
            ));
        }
        if self.expected_widget_generation == Some(0) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidAction,
                "in_process_qt expected_widget_generation must be non-zero",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InProcessQtRegistration {
    pub connection_id: String,
    pub task_id: String,
    pub process_id: u32,
    pub window_handle: u64,
    pub document_generation: u64,
    pub readiness: InProcessQtReadiness,
    pub queue: InProcessQtQueuePolicy,
    #[serde(default)]
    pub widgets: Vec<QtWidgetDescriptor>,
}

impl InProcessQtRegistration {
    fn into_capability(
        self,
    ) -> ComputerUseResult<(InProcessQtCapability, Vec<QtWidgetDescriptor>)> {
        let capability = InProcessQtCapability {
            mode: CaptureMode::InProcessQt,
            readiness: self.readiness,
            target: InProcessQtTargetBinding {
                connection_id: self.connection_id,
                task_id: self.task_id,
                process_id: self.process_id,
                window_handle: self.window_handle,
                document_generation: self.document_generation,
            },
            queue: self.queue,
        };
        capability.validate().map_err(|error| {
            ComputerUseError::new(ComputerUseErrorCode::InvalidTarget, error.to_string())
        })?;
        for widget in &self.widgets {
            widget.validate()?;
        }
        Ok((capability, self.widgets))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InProcessQtDocumentLoadEvent {
    pub hook_id: String,
    pub process_id: u32,
    pub window_handle: u64,
    pub document_generation: u64,
    pub readiness: InProcessQtReadiness,
}

pub type DocumentLoadCallback = Arc<dyn Fn(InProcessQtDocumentLoadEvent) + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InProcessQtDiscovery {
    pub supported: bool,
    pub mode: CaptureMode,
    pub readiness: InProcessQtReadiness,
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability: Option<InProcessQtCapability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<QtWidgetDescriptor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ambiguous_object_names: Vec<String>,
}

impl InProcessQtDiscovery {
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            supported: false,
            mode: CaptureMode::InProcessQt,
            readiness: InProcessQtReadiness::Unavailable,
            ready: false,
            hook_id: None,
            capability: None,
            widgets: Vec::new(),
            ambiguous_object_names: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InProcessQtQueuedCommand {
    pub command_id: String,
    pub request: InProcessQtCaptureRequest,
    pub enqueued_unix_ms: u64,
}

#[derive(Clone, Debug)]
pub struct InProcessQtAdapterResult {
    pub command_id: String,
    pub target: InProcessQtTargetBinding,
    pub widget: QtWidgetIdentity,
    pub bgra: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub failure: Option<InProcessQtFailure>,
    pub failure_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InProcessQtCaptureOutput {
    pub png_data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub frame_digest: u64,
    pub receipt: InProcessQtCaptureReceipt,
    pub assessment: FrameAssessment,
    pub widget: QtWidgetDescriptor,
    pub document_generation: u64,
}

struct PendingCommand {
    command_id: String,
    request: InProcessQtCaptureRequest,
    descriptor: QtWidgetDescriptor,
    enqueued_at: Instant,
    deadline_at: Instant,
    enqueued_unix_ms: u64,
    dispatched: bool,
    responder: Option<oneshot::Sender<ComputerUseResult<InProcessQtCaptureOutput>>>,
}

struct HookEntry {
    hook_id: String,
    hook_secret: String,
    capability: InProcessQtCapability,
    widgets: Vec<QtWidgetDescriptor>,
    pending: VecDeque<PendingCommand>,
    document_load_callbacks: Vec<DocumentLoadCallback>,
}

#[derive(Default)]
struct RegistryState {
    hooks_by_id: HashMap<String, HookEntry>,
    target_to_hook_id: HashMap<(u32, u64), String>,
}

#[derive(Clone)]
pub struct InProcessQtRegistry {
    state: Arc<Mutex<RegistryState>>,
    notify: Arc<Notify>,
}

impl Default for InProcessQtRegistry {
    fn default() -> Self {
        Self::new()
    }
}

pub struct InProcessQtHookHandle {
    registry: InProcessQtRegistry,
    hook_id: String,
    hook_secret: String,
    active: bool,
}

impl InProcessQtHookHandle {
    #[must_use]
    pub fn hook_id(&self) -> &str {
        &self.hook_id
    }

    #[must_use]
    pub fn hook_secret(&self) -> &str {
        &self.hook_secret
    }

    pub fn unregister(mut self) -> ComputerUseResult<usize> {
        self.active = false;
        self.registry
            .unregister_hook(&self.hook_id, &self.hook_secret)
    }
}

impl Drop for InProcessQtHookHandle {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            let _ = self
                .registry
                .unregister_hook(&self.hook_id, &self.hook_secret);
        }
    }
}

fn unix_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

fn ambiguous_names(widgets: &[QtWidgetDescriptor]) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for widget in widgets {
        if let Some(name) = widget.identity.object_name.as_deref() {
            *counts.entry(name).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|&(_, count)| count > 1)
        .map(|(name, _)| name.to_owned())
        .collect()
}

fn pre_dispatch_error(
    code: ComputerUseErrorCode,
    message: impl Into<String>,
    suggested_fallback: Option<&str>,
    receipt: Option<InProcessQtCaptureReceipt>,
) -> ComputerUseError {
    ComputerUseError::new(code, message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::PreDispatch),
        action_attempted: Some(false),
        input_sent: Some(ComputerUseInputState::NotSent),
        fresh_observation_required: Some(true),
        suggested_fallback: suggested_fallback.map(str::to_owned),
        in_process_qt: receipt,
        ..Default::default()
    })
}

fn refused_receipt(
    target: &InProcessQtTargetBinding,
    widget: &QtWidgetIdentity,
    failure: InProcessQtFailure,
) -> Option<InProcessQtCaptureReceipt> {
    let receipt = InProcessQtCaptureReceipt {
        status: match failure {
            InProcessQtFailure::Expired => InProcessQtCommandStatus::Expired,
            InProcessQtFailure::Disconnected => InProcessQtCommandStatus::Disconnected,
            _ => InProcessQtCommandStatus::Refused,
        },
        target: target.clone(),
        widget: widget.clone(),
        assessment: None,
        failure: Some(failure),
    };
    receipt.validate().ok().map(|()| receipt)
}

fn error_for_failure(
    failure: InProcessQtFailure,
    message: impl Into<String>,
    receipt: Option<InProcessQtCaptureReceipt>,
    timed_out: Option<bool>,
) -> ComputerUseError {
    let code = match failure {
        InProcessQtFailure::UnsupportedCaptureMode | InProcessQtFailure::NotReady => {
            ComputerUseErrorCode::BackendUnavailable
        }
        InProcessQtFailure::InvalidBinding | InProcessQtFailure::Expired => {
            ComputerUseErrorCode::StaleObservation
        }
        InProcessQtFailure::WidgetUnavailable | InProcessQtFailure::AmbiguousWidget => {
            ComputerUseErrorCode::InvalidTarget
        }
        InProcessQtFailure::QueueFull | InProcessQtFailure::Disconnected => {
            ComputerUseErrorCode::CaptureFailed
        }
        InProcessQtFailure::BlankCapture => ComputerUseErrorCode::BlankCapture,
    };
    ComputerUseError::new(code, message).with_details(ComputerUseErrorDetails {
        phase: Some(ComputerUseErrorPhase::EvidenceDispatch),
        action_attempted: Some(false),
        input_sent: Some(ComputerUseInputState::NotSent),
        timed_out,
        fresh_observation_required: Some(true),
        suggested_fallback: matches!(
            failure,
            InProcessQtFailure::UnsupportedCaptureMode | InProcessQtFailure::Disconnected
        )
        .then(|| "pixels_only".to_owned()),
        in_process_qt: receipt,
        ..Default::default()
    })
}

fn resolve_widget_descriptor<'a>(
    widgets: &'a [QtWidgetDescriptor],
    selector: &InProcessQtWidgetSelector,
) -> Result<&'a QtWidgetDescriptor, (InProcessQtFailure, String)> {
    if let Some(widget_path) = selector.widget_path.as_deref() {
        let mut path_matches = widgets
            .iter()
            .filter(|widget| widget.identity.widget_path == widget_path);
        let Some(matched) = path_matches.next() else {
            return Err((
                InProcessQtFailure::WidgetUnavailable,
                format!("Qt widget '{widget_path}' is absent or destroyed"),
            ));
        };
        if path_matches.next().is_some() {
            return Err((
                InProcessQtFailure::AmbiguousWidget,
                format!("Qt widget path '{widget_path}' matched multiple live widgets"),
            ));
        }
        if let Some(expected_name) = selector.object_name.as_deref()
            && matched.identity.object_name.as_deref() != Some(expected_name)
        {
            return Err((
                InProcessQtFailure::WidgetUnavailable,
                format!(
                    "Qt widget '{widget_path}' object_name does not match requested '{expected_name}'"
                ),
            ));
        }
        if let Some(expected_generation) = selector.expected_widget_generation
            && matched.identity.widget_generation != expected_generation
        {
            return Err((
                InProcessQtFailure::WidgetUnavailable,
                format!("Qt widget '{widget_path}' generation changed (recreated or destroyed)"),
            ));
        }
        return Ok(matched);
    }

    let object_name = selector
        .object_name
        .as_deref()
        .expect("selector validated non-empty object_name or widget_path");
    let matches: Vec<&QtWidgetDescriptor> = widgets
        .iter()
        .filter(|widget| widget.identity.object_name.as_deref() == Some(object_name))
        .collect();
    match matches.as_slice() {
        [] => Err((
            InProcessQtFailure::WidgetUnavailable,
            format!("no live Qt widget has object_name '{object_name}'"),
        )),
        [matched] => {
            if let Some(expected_generation) = selector.expected_widget_generation
                && matched.identity.widget_generation != expected_generation
            {
                return Err((
                    InProcessQtFailure::WidgetUnavailable,
                    format!(
                        "Qt widget '{object_name}' generation changed (recreated or destroyed)"
                    ),
                ));
            }
            Ok(*matched)
        }
        _ => Err((
            InProcessQtFailure::AmbiguousWidget,
            format!(
                "object_name '{object_name}' matched {} Qt widgets; pass an explicit widget_path",
                matches.len()
            ),
        )),
    }
}

fn resolve_command_with_failure(
    cmd: PendingCommand,
    failure: InProcessQtFailure,
    message: String,
    timed_out: Option<bool>,
) {
    if let Some(responder) = cmd.responder {
        let receipt = refused_receipt(&cmd.request.target, &cmd.request.widget, failure);
        let _ = responder.send(Err(error_for_failure(failure, message, receipt, timed_out)));
    }
}

fn prune_expired(entry: &mut HookEntry, now: Instant) {
    let mut keep = VecDeque::with_capacity(entry.pending.len());
    while let Some(cmd) = entry.pending.pop_front() {
        if now >= cmd.deadline_at {
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::Expired,
                "in-process Qt capture command expired before completion".into(),
                Some(true),
            );
        } else {
            keep.push_back(cmd);
        }
    }
    entry.pending = keep;
}

impl InProcessQtRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(RegistryState::default())),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn register_capture_hook(
        &self,
        registration: InProcessQtRegistration,
    ) -> ComputerUseResult<InProcessQtHookHandle> {
        let (capability, widgets) = registration.into_capability()?;
        let target_key = (
            capability.target.process_id,
            capability.target.window_handle,
        );
        let hook_id = format!("qt-hook-{}", Uuid::new_v4());
        let hook_secret = format!("qt-secret-{}", Uuid::new_v4());
        let mut guard = self.state.lock().map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "in-process Qt registry lock poisoned",
            )
        })?;
        if guard.target_to_hook_id.contains_key(&target_key) {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "an in-process Qt capture hook is already registered for this PID/HWND",
            ));
        }
        guard.target_to_hook_id.insert(target_key, hook_id.clone());
        guard.hooks_by_id.insert(
            hook_id.clone(),
            HookEntry {
                hook_id: hook_id.clone(),
                hook_secret: hook_secret.clone(),
                capability,
                widgets,
                pending: VecDeque::new(),
                document_load_callbacks: Vec::new(),
            },
        );
        self.notify.notify_waiters();
        Ok(InProcessQtHookHandle {
            registry: self.clone(),
            hook_id,
            hook_secret,
            active: true,
        })
    }

    pub fn run_on_document_load<F>(
        &self,
        hook_id: &str,
        hook_secret: &str,
        callback: F,
    ) -> ComputerUseResult<()>
    where
        F: Fn(InProcessQtDocumentLoadEvent) + Send + Sync + 'static,
    {
        let mut guard = self.state.lock().map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "in-process Qt registry lock poisoned",
            )
        })?;
        let entry = guard.hooks_by_id.get_mut(hook_id).ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "in-process Qt hook was not found or already unregistered",
            )
        })?;
        if entry.hook_secret != hook_secret {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "in-process Qt hook secret mismatch",
            ));
        }
        entry.document_load_callbacks.push(Arc::new(callback));
        Ok(())
    }

    pub fn notify_document_load(
        &self,
        hook_id: &str,
        hook_secret: &str,
        document_generation: u64,
        readiness: InProcessQtReadiness,
        widgets: Vec<QtWidgetDescriptor>,
    ) -> ComputerUseResult<usize> {
        if document_generation == 0 {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "document_generation must be non-zero",
            ));
        }
        for widget in &widgets {
            widget.validate()?;
        }
        let (event, callbacks, generation_changed) = {
            let mut guard = self.state.lock().map_err(|_| {
                ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "in-process Qt registry lock poisoned",
                )
            })?;
            let entry = guard.hooks_by_id.get_mut(hook_id).ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "in-process Qt hook was not found or already unregistered",
                )
            })?;
            if entry.hook_secret != hook_secret {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "in-process Qt hook secret mismatch",
                ));
            }
            let previous_gen = entry.capability.target.document_generation;
            if document_generation < previous_gen {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::StaleObservation,
                    "in-process Qt document generation moved backwards",
                ));
            }
            let generation_changed = document_generation != previous_gen;
            entry.capability.target.document_generation = document_generation;
            entry.capability.readiness = readiness;
            entry.widgets = widgets;
            if generation_changed || readiness != InProcessQtReadiness::Ready {
                let (failure, message) = if readiness == InProcessQtReadiness::Disconnected {
                    (
                        InProcessQtFailure::Disconnected,
                        "in-process Qt adapter disconnected during document transition".into(),
                    )
                } else if generation_changed {
                    (
                        InProcessQtFailure::InvalidBinding,
                        format!(
                            "in-process Qt document generation changed from {previous_gen} to {document_generation}"
                        ),
                    )
                } else {
                    (
                        InProcessQtFailure::NotReady,
                        "in-process Qt adapter is waiting for document construction".into(),
                    )
                };
                while let Some(cmd) = entry.pending.pop_front() {
                    resolve_command_with_failure(cmd, failure, message.clone(), None);
                }
            } else if !entry.pending.is_empty() {
                // A widget can be replaced while its document stays open. A
                // dispatched command remains pending until its reply arrives.
                let pending = std::mem::take(&mut entry.pending);
                for cmd in pending {
                    let mut matches = entry.widgets.iter().filter(|widget| {
                        widget.identity.widget_path == cmd.request.widget.widget_path
                    });
                    if matches.next() == Some(&cmd.descriptor) && matches.next().is_none() {
                        entry.pending.push_back(cmd);
                    } else {
                        resolve_command_with_failure(
                            cmd,
                            InProcessQtFailure::InvalidBinding,
                            "in-process Qt widget changed before capture completed".into(),
                            None,
                        );
                    }
                }
            }
            let event = InProcessQtDocumentLoadEvent {
                hook_id: entry.hook_id.clone(),
                process_id: entry.capability.target.process_id,
                window_handle: entry.capability.target.window_handle,
                document_generation,
                readiness,
            };
            let callbacks = if generation_changed || readiness == InProcessQtReadiness::Ready {
                entry.document_load_callbacks.clone()
            } else {
                Vec::new()
            };
            (event, callbacks, generation_changed)
        };
        self.notify.notify_waiters();
        let invoked = if generation_changed || event.readiness == InProcessQtReadiness::Ready {
            let count = callbacks.len();
            for callback in callbacks {
                callback(event.clone());
            }
            count
        } else {
            0
        };
        Ok(invoked)
    }

    pub fn unregister_hook(&self, hook_id: &str, hook_secret: &str) -> ComputerUseResult<usize> {
        let (mut entry, callbacks) = {
            let mut guard = self.state.lock().map_err(|_| {
                ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "in-process Qt registry lock poisoned",
                )
            })?;
            let existing = guard.hooks_by_id.get(hook_id).ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "in-process Qt hook was not found",
                )
            })?;
            if existing.hook_secret != hook_secret {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "in-process Qt hook secret mismatch",
                ));
            }
            let mut entry = guard
                .hooks_by_id
                .remove(hook_id)
                .expect("checked hook_id exists");
            let target_key = (
                entry.capability.target.process_id,
                entry.capability.target.window_handle,
            );
            guard.target_to_hook_id.remove(&target_key);
            entry.capability.readiness = InProcessQtReadiness::Disconnected;
            // Drop callbacks outside the registry lock so destructors can unregister other hooks.
            let callbacks = std::mem::take(&mut entry.document_load_callbacks);
            (entry, callbacks)
        };
        drop(callbacks);
        let mut cancelled = 0;
        while let Some(cmd) = entry.pending.pop_front() {
            cancelled += 1;
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::Disconnected,
                "in-process Qt capture hook unregistered or disconnected".into(),
                None,
            );
        }
        self.notify.notify_waiters();
        Ok(cancelled)
    }

    #[must_use]
    pub fn discovery_for_target(
        &self,
        process_id: u32,
        window_handle: u64,
    ) -> InProcessQtDiscovery {
        let Ok(guard) = self.state.lock() else {
            return InProcessQtDiscovery::unavailable();
        };
        let Some(hook_id) = guard.target_to_hook_id.get(&(process_id, window_handle)) else {
            return InProcessQtDiscovery::unavailable();
        };
        let Some(entry) = guard.hooks_by_id.get(hook_id) else {
            return InProcessQtDiscovery::unavailable();
        };
        let ready = entry.capability.readiness == InProcessQtReadiness::Ready;
        InProcessQtDiscovery {
            supported: entry.capability.readiness != InProcessQtReadiness::Unavailable,
            mode: CaptureMode::InProcessQt,
            readiness: entry.capability.readiness,
            ready,
            hook_id: Some(entry.hook_id.clone()),
            capability: Some(entry.capability.clone()),
            widgets: entry.widgets.clone(),
            ambiguous_object_names: ambiguous_names(&entry.widgets),
        }
    }

    #[must_use]
    pub fn all_discoveries(&self) -> Vec<InProcessQtDiscovery> {
        let Ok(guard) = self.state.lock() else {
            return Vec::new();
        };
        guard
            .hooks_by_id
            .values()
            .map(|entry| InProcessQtDiscovery {
                supported: entry.capability.readiness != InProcessQtReadiness::Unavailable,
                mode: CaptureMode::InProcessQt,
                readiness: entry.capability.readiness,
                ready: entry.capability.readiness == InProcessQtReadiness::Ready,
                hook_id: Some(entry.hook_id.clone()),
                capability: Some(entry.capability.clone()),
                widgets: entry.widgets.clone(),
                ambiguous_object_names: ambiguous_names(&entry.widgets),
            })
            .collect()
    }

    pub fn try_dequeue_command(
        &self,
        hook_id: &str,
        hook_secret: &str,
    ) -> ComputerUseResult<Option<InProcessQtQueuedCommand>> {
        let mut guard = self.state.lock().map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "in-process Qt registry lock poisoned",
            )
        })?;
        let entry = guard.hooks_by_id.get_mut(hook_id).ok_or_else(|| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "in-process Qt capture hook disconnected",
            )
        })?;
        if entry.hook_secret != hook_secret {
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::InvalidTarget,
                "in-process Qt hook secret mismatch",
            ));
        }
        prune_expired(entry, Instant::now());
        for cmd in &mut entry.pending {
            if !cmd.dispatched {
                cmd.dispatched = true;
                return Ok(Some(InProcessQtQueuedCommand {
                    command_id: cmd.command_id.clone(),
                    request: cmd.request.clone(),
                    enqueued_unix_ms: cmd.enqueued_unix_ms,
                }));
            }
        }
        Ok(None)
    }

    pub async fn poll_next_command(
        &self,
        hook_id: &str,
        hook_secret: &str,
        timeout: Duration,
    ) -> ComputerUseResult<Option<InProcessQtQueuedCommand>> {
        let deadline =
            Instant::now() + timeout.min(Duration::from_millis(MAX_QT_COMMAND_LIFETIME_MS));
        loop {
            let notified = self.notify.notified();
            if let Some(command) = self.try_dequeue_command(hook_id, hook_secret)? {
                return Ok(Some(command));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let remaining = deadline.saturating_duration_since(now);
            let _ = tokio::time::timeout(remaining, notified).await;
        }
    }

    pub fn enqueue_capture(
        &self,
        process_id: u32,
        window_handle: u64,
        selector: &InProcessQtWidgetSelector,
        deadline_ms: Option<u64>,
    ) -> ComputerUseResult<(
        String,
        QtWidgetDescriptor,
        Instant,
        oneshot::Receiver<ComputerUseResult<InProcessQtCaptureOutput>>,
    )> {
        selector.validate()?;
        let mut guard = self.state.lock().map_err(|_| {
            ComputerUseError::new(
                ComputerUseErrorCode::BackendUnavailable,
                "in-process Qt registry lock poisoned",
            )
        })?;
        let Some(hook_id) = guard
            .target_to_hook_id
            .get(&(process_id, window_handle))
            .cloned()
        else {
            return Err(pre_dispatch_error(
                ComputerUseErrorCode::BackendUnavailable,
                "capture_mode=in_process_qt is unsupported: no live in-process Qt hook is registered for this window",
                Some("pixels_only"),
                None,
            ));
        };
        let entry = guard.hooks_by_id.get_mut(&hook_id).ok_or_else(|| {
            pre_dispatch_error(
                ComputerUseErrorCode::BackendUnavailable,
                "capture_mode=in_process_qt hook registration vanished",
                Some("pixels_only"),
                None,
            )
        })?;
        let now = Instant::now();
        prune_expired(entry, now);

        match entry.capability.readiness {
            InProcessQtReadiness::Ready => {}
            InProcessQtReadiness::Unavailable => {
                return Err(pre_dispatch_error(
                    ComputerUseErrorCode::BackendUnavailable,
                    "in-process Qt capture is unsupported by this adapter",
                    Some("pixels_only"),
                    None,
                ));
            }
            InProcessQtReadiness::WaitingForDocument => {
                return Err(pre_dispatch_error(
                    ComputerUseErrorCode::BackendUnavailable,
                    "in-process Qt UI is still waiting for document construction",
                    None,
                    None,
                ));
            }
            InProcessQtReadiness::Disconnected => {
                return Err(pre_dispatch_error(
                    ComputerUseErrorCode::CaptureFailed,
                    "in-process Qt adapter has disconnected",
                    Some("pixels_only"),
                    None,
                ));
            }
        }

        let descriptor = resolve_widget_descriptor(&entry.widgets, selector)
            .map_err(|(failure, message)| error_for_failure(failure, message, None, None))?
            .clone();

        let requested_deadline = deadline_ms.unwrap_or(DEFAULT_QT_CAPTURE_DEADLINE_MS);
        let effective_deadline =
            requested_deadline.min(entry.capability.queue.max_command_lifetime_ms);
        let request = InProcessQtCaptureRequest {
            target: entry.capability.target.clone(),
            widget: descriptor.identity.clone(),
            deadline_ms: effective_deadline,
        };
        if let Err(error) = request.validate(&entry.capability) {
            return Err(pre_dispatch_error(
                ComputerUseErrorCode::InvalidAction,
                error.to_string(),
                None,
                None,
            ));
        }
        if entry.pending.len() >= entry.capability.queue.max_depth as usize {
            let receipt = refused_receipt(
                &entry.capability.target,
                &descriptor.identity,
                InProcessQtFailure::QueueFull,
            );
            return Err(error_for_failure(
                InProcessQtFailure::QueueFull,
                format!(
                    "in-process Qt capture queue is full (max_depth={})",
                    entry.capability.queue.max_depth
                ),
                receipt,
                None,
            ));
        }

        let command_id = format!("qt-cmd-{}", Uuid::new_v4());
        let deadline_at = now + Duration::from_millis(effective_deadline);
        let (tx, rx) = oneshot::channel();
        entry.pending.push_back(PendingCommand {
            command_id: command_id.clone(),
            request,
            descriptor: descriptor.clone(),
            enqueued_at: now,
            deadline_at,
            enqueued_unix_ms: unix_time_millis(),
            dispatched: false,
            responder: Some(tx),
        });
        self.notify.notify_waiters();
        Ok((command_id, descriptor, deadline_at, rx))
    }

    pub fn cancel_pending_command(&self, process_id: u32, window_handle: u64, command_id: &str) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let Some(hook_id) = guard
            .target_to_hook_id
            .get(&(process_id, window_handle))
            .cloned()
        else {
            return;
        };
        let Some(entry) = guard.hooks_by_id.get_mut(&hook_id) else {
            return;
        };
        if let Some(pos) = entry
            .pending
            .iter()
            .position(|cmd| cmd.command_id == command_id)
            && let Some(cmd) = entry.pending.remove(pos)
        {
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::Expired,
                "in-process Qt capture command expired before adapter returned pixels".into(),
                Some(true),
            );
        }
    }

    pub fn complete_command(
        &self,
        hook_id: &str,
        hook_secret: &str,
        result: InProcessQtAdapterResult,
    ) -> ComputerUseResult<InProcessQtCaptureReceipt> {
        let (cmd, current_target) = {
            let mut guard = self.state.lock().map_err(|_| {
                ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "in-process Qt registry lock poisoned",
                )
            })?;
            let entry = guard.hooks_by_id.get_mut(hook_id).ok_or_else(|| {
                ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "in-process Qt hook was not found or already disconnected",
                )
            })?;
            if entry.hook_secret != hook_secret {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidTarget,
                    "in-process Qt hook secret mismatch",
                ));
            }
            let pos = entry
                .pending
                .iter()
                .position(|cmd| cmd.command_id == result.command_id)
                .ok_or_else(|| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::StaleObservation,
                        "in-process Qt command was already completed, expired, or cancelled",
                    )
                })?;
            let cmd = entry.pending.remove(pos).expect("position validated");
            (cmd, entry.capability.target.clone())
        };

        if cmd.request.target != current_target || result.target != cmd.request.target {
            let message =
                "in-process Qt target or document_generation changed before completion".to_owned();
            let receipt = refused_receipt(
                &cmd.request.target,
                &cmd.request.widget,
                InProcessQtFailure::InvalidBinding,
            );
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::InvalidBinding,
                message.clone(),
                None,
            );
            return Err(error_for_failure(
                InProcessQtFailure::InvalidBinding,
                message,
                receipt,
                None,
            ));
        }

        if Instant::now() >= cmd.deadline_at {
            let message = "in-process Qt capture command expired before completion".to_owned();
            let receipt = refused_receipt(
                &cmd.request.target,
                &cmd.request.widget,
                InProcessQtFailure::Expired,
            );
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::Expired,
                message.clone(),
                Some(true),
            );
            return Err(error_for_failure(
                InProcessQtFailure::Expired,
                message,
                receipt,
                Some(true),
            ));
        }

        if result.widget != cmd.request.widget {
            let message =
                "in-process Qt completed widget identity differs from the bound target".to_owned();
            let receipt = refused_receipt(
                &cmd.request.target,
                &cmd.request.widget,
                InProcessQtFailure::WidgetUnavailable,
            );
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::WidgetUnavailable,
                message.clone(),
                None,
            );
            return Err(error_for_failure(
                InProcessQtFailure::WidgetUnavailable,
                message,
                receipt,
                None,
            ));
        }

        if let Some(failure) = result.failure {
            if failure == InProcessQtFailure::BlankCapture {
                let message =
                    "in-process Qt blank_capture failure requires assessed BGRA pixels".to_owned();
                if let Some(responder) = cmd.responder {
                    let _ = responder.send(Err(ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        message.clone(),
                    )));
                }
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::InvalidAction,
                    message,
                ));
            }
            let message = result
                .failure_message
                .unwrap_or_else(|| format!("in-process Qt capture refused ({failure:?})"));
            let receipt = refused_receipt(&cmd.request.target, &cmd.request.widget, failure)
                .ok_or_else(|| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        "in-process Qt failure receipt failed protocol validation",
                    )
                })?;
            resolve_command_with_failure(cmd, failure, message, None);
            return Ok(receipt);
        }

        let Some(bgra) = result.bgra else {
            let message = "in-process Qt completion succeeded without BGRA pixel bytes".to_owned();
            resolve_command_with_failure(
                cmd,
                InProcessQtFailure::WidgetUnavailable,
                message.clone(),
                None,
            );
            return Err(ComputerUseError::new(
                ComputerUseErrorCode::CaptureFailed,
                message,
            ));
        };

        let elapsed = cmd.enqueued_at.elapsed();
        let assessment = assess_bgra(CaptureMode::InProcessQt, &bgra, result.width, result.height);
        match assessment {
            Err(error) => {
                let message = format!("in-process Qt returned invalid BGRA buffer: {error}");
                if let Some(responder) = cmd.responder {
                    let _ = responder.send(Err(ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        message.clone(),
                    )));
                }
                Err(ComputerUseError::new(
                    ComputerUseErrorCode::CaptureFailed,
                    message,
                ))
            }
            Ok(FrameAssessment::BlankCapture { .. }) => {
                let blank_error = assess_frame_quality(
                    CaptureMode::InProcessQt,
                    &bgra,
                    result.width,
                    result.height,
                )
                .expect_err("BlankCapture assessment must fail closed");
                let frame_assessment = blank_error
                    .details
                    .as_ref()
                    .and_then(|details| details.frame_quality.clone());
                let receipt = InProcessQtCaptureReceipt {
                    status: InProcessQtCommandStatus::BlankCapture,
                    target: cmd.request.target.clone(),
                    widget: cmd.request.widget.clone(),
                    assessment: frame_assessment.clone(),
                    failure: Some(InProcessQtFailure::BlankCapture),
                };
                receipt.validate().map_err(|error| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        format!("blank in-process Qt receipt failed validation: {error}"),
                    )
                })?;
                if let Some(responder) = cmd.responder {
                    let err = ComputerUseError::new(
                        ComputerUseErrorCode::BlankCapture,
                        blank_error.message.clone(),
                    )
                    .with_details(ComputerUseErrorDetails {
                        phase: Some(ComputerUseErrorPhase::EvidenceDispatch),
                        action_attempted: Some(false),
                        input_sent: Some(ComputerUseInputState::NotSent),
                        fresh_observation_required: Some(true),
                        frame_quality: frame_assessment,
                        in_process_qt: Some(receipt.clone()),
                        ..Default::default()
                    });
                    let _ = responder.send(Err(err));
                }
                Ok(receipt)
            }
            Ok(assessment @ FrameAssessment::Informative { .. }) => {
                let encoded = match prepare_exact_frame_with_mode(
                    CaptureMode::InProcessQt,
                    &bgra,
                    result.width,
                    result.height,
                    false,
                    elapsed,
                    FramePurpose::Publication,
                ) {
                    Ok(encoded) => encoded,
                    Err(error) => {
                        if let Some(responder) = cmd.responder {
                            let _ = responder.send(Err(error.clone()));
                        }
                        return Err(error);
                    }
                };
                let receipt = InProcessQtCaptureReceipt {
                    status: InProcessQtCommandStatus::Captured,
                    target: cmd.request.target.clone(),
                    widget: cmd.request.widget.clone(),
                    assessment: Some(assessment.clone()),
                    failure: None,
                };
                receipt.validate().map_err(|error| {
                    ComputerUseError::new(
                        ComputerUseErrorCode::CaptureFailed,
                        format!("in-process Qt capture receipt failed validation: {error}"),
                    )
                })?;
                let output = InProcessQtCaptureOutput {
                    png_data: encoded.data,
                    width: result.width,
                    height: result.height,
                    frame_digest: encoded
                        .frame_digest
                        .expect("publication includes RGB digest"),
                    receipt: receipt.clone(),
                    assessment,
                    widget: cmd.descriptor,
                    document_generation: cmd.request.target.document_generation,
                };
                if let Some(responder) = cmd.responder {
                    let _ = responder.send(Ok(output));
                }
                Ok(receipt)
            }
        }
    }

    pub async fn capture_widget(
        &self,
        process_id: u32,
        window_handle: u64,
        selector: &InProcessQtWidgetSelector,
        timeout_ms: Option<u64>,
    ) -> ComputerUseResult<InProcessQtCaptureOutput> {
        selector.validate()?;
        let wait_ms = timeout_ms
            .unwrap_or(DEFAULT_QT_CAPTURE_DEADLINE_MS)
            .clamp(1, MAX_QT_COMMAND_LIFETIME_MS);
        let overall_deadline = Instant::now() + Duration::from_millis(wait_ms);

        // Wait up to wait_ms if the adapter has registered a hook in WaitingForDocument
        // readiness before timing out on readiness.
        loop {
            let notified = self.notify.notified();
            let discovery = self.discovery_for_target(process_id, window_handle);
            if !discovery.supported {
                return Err(pre_dispatch_error(
                    ComputerUseErrorCode::BackendUnavailable,
                    "capture_mode=in_process_qt is unsupported: no live in-process Qt hook is registered for this window",
                    Some("pixels_only"),
                    None,
                ));
            }
            if discovery.readiness == InProcessQtReadiness::Disconnected {
                return Err(error_for_failure(
                    InProcessQtFailure::Disconnected,
                    "in-process Qt adapter disconnected",
                    None,
                    None,
                ));
            }
            if discovery.readiness == InProcessQtReadiness::Ready {
                break;
            }
            let now = Instant::now();
            if now >= overall_deadline {
                return Err(ComputerUseError::new(
                    ComputerUseErrorCode::BackendUnavailable,
                    "in-process Qt readiness handshake timed out waiting for document construction",
                )
                .with_details(ComputerUseErrorDetails {
                    phase: Some(ComputerUseErrorPhase::PreDispatch),
                    action_attempted: Some(false),
                    input_sent: Some(ComputerUseInputState::NotSent),
                    timed_out: Some(true),
                    fresh_observation_required: Some(true),
                    ..Default::default()
                }));
            }
            let remaining = overall_deadline.saturating_duration_since(now);
            let _ = tokio::time::timeout(remaining, notified).await;
        }

        let remaining_ms = overall_deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, u128::from(MAX_QT_COMMAND_LIFETIME_MS)) as u64;
        let (command_id, _descriptor, command_deadline, rx) =
            self.enqueue_capture(process_id, window_handle, selector, Some(remaining_ms))?;
        let wait_deadline = tokio::time::Instant::from_std(command_deadline.min(overall_deadline));

        match tokio::time::timeout_at(wait_deadline, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                self.cancel_pending_command(process_id, window_handle, &command_id);
                Err(error_for_failure(
                    InProcessQtFailure::Disconnected,
                    "in-process Qt hook disconnected before replying",
                    None,
                    None,
                ))
            }
            Err(_) => {
                self.cancel_pending_command(process_id, window_handle, &command_id);
                Err(error_for_failure(
                    InProcessQtFailure::Expired,
                    "in-process Qt capture timed out before the adapter returned pixels",
                    None,
                    Some(true),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests;
