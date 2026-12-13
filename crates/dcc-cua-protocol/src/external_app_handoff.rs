//! Exact-bound Chromium external-app protocol handoff and redacted receipt contract.
//!
//! Models browser click delivery, native external-app prompt observation,
//! consent/integrity/overlay verification, cold vs warm handler delivery,
//! operator-intervention resume, and strictly allowlisted shareable receipts.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const EXTERNAL_APP_HANDOFF_RECEIPT_SCHEMA: &str = "dcc-cua.external-app-handoff-receipt.v1";
pub const MAX_BOUND_ID_CHARS: usize = 128;
pub const MAX_SCHEME_CHARS: usize = 64;
pub const MAX_ORIGIN_CHARS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessIntegrityLevel {
    Low,
    Medium,
    High,
    System,
    Unknown,
}

impl ProcessIntegrityLevel {
    #[must_use]
    pub const fn matches_ordinary(self, other: Self) -> bool {
        !matches!(self, Self::Unknown)
            && !matches!(other, Self::Unknown)
            && matches!(
                (self, other),
                (Self::Low, Self::Low)
                    | (Self::Medium, Self::Medium)
                    | (Self::High, Self::High)
                    | (Self::System, Self::System)
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptLocale {
    EnUs,
    ZhCn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayState {
    Clear,
    RuntimeOverlayYielded,
    ForeignOccluder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentState {
    Granted,
    Denied,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalAppDeliveryStatus {
    NotAttempted,
    UnresolvedInferred,
    ConfirmedColdLaunch,
    ConfirmedWarmInstance,
}

impl ExternalAppDeliveryStatus {
    #[must_use]
    pub const fn is_confirmed(self) -> bool {
        matches!(
            self,
            Self::ConfirmedColdLaunch | Self::ConfirmedWarmInstance
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalAppHandoffOutcome {
    Confirmed,
    Unresolved,
    Refused,
    PausedForOperator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalAppRefusalReason {
    HandlerMissing,
    HandlerIdentityMismatch,
    StaleObservation,
    ForeignOccluder,
    IntegrityMismatch,
    ConsentDenied,
    ConsentMissing,
    BrowserBindingChanged,
    OriginOrSchemeMismatch,
    PromptNotObserved,
    AlreadyDelivered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppHandoffPhases {
    pub web_click_delivered: bool,
    pub native_prompt_observed: bool,
    pub confirmation_dispatched: bool,
    pub delivery_status: ExternalAppDeliveryStatus,
}

impl Default for ExternalAppHandoffPhases {
    fn default() -> Self {
        Self {
            web_click_delivered: false,
            native_prompt_observed: false,
            confirmation_dispatched: false,
            delivery_status: ExternalAppDeliveryStatus::NotAttempted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppPromptClassification {
    pub locale: PromptLocale,
    pub confirm_button_present: bool,
    pub cancel_button_present: bool,
    pub scheme_mentioned: bool,
}

/// Content-free classifier for native Chromium external-app confirmation dialogs.
/// Never retains window titles, prompt text, callback URIs, or button labels.
#[must_use]
pub fn classify_chromium_external_app_prompt(
    window_title: &str,
    prompt_text: &str,
    confirm_label: &str,
    cancel_label: &str,
    expected_scheme: &str,
) -> Option<ExternalAppPromptClassification> {
    let title_lower = window_title.to_ascii_lowercase();
    let prompt_lower = prompt_text.to_ascii_lowercase();
    let confirm_lower = confirm_label.to_ascii_lowercase();
    let cancel_lower = cancel_label.to_ascii_lowercase();
    let scheme_lower = expected_scheme.to_ascii_lowercase();

    let scheme_mentioned = !scheme_lower.is_empty()
        && (title_lower.contains(&scheme_lower) || prompt_lower.contains(&scheme_lower));

    let is_zh_cn = window_title.contains("要打开")
        || prompt_text.contains("想打开此应用")
        || confirm_label.starts_with("打开")
        || cancel_label.trim() == "取消";

    if is_zh_cn {
        let confirm_present = confirm_label.trim().starts_with("打开");
        let cancel_present = cancel_label.trim() == "取消";
        if confirm_present || window_title.contains("要打开") {
            return Some(ExternalAppPromptClassification {
                locale: PromptLocale::ZhCn,
                confirm_button_present: confirm_present,
                cancel_button_present: cancel_present,
                scheme_mentioned,
            });
        }
    }

    let is_en_us = title_lower.starts_with("open ")
        || prompt_lower.contains("wants to open this application")
        || confirm_lower.starts_with("open ")
        || cancel_lower.trim() == "cancel";

    if is_en_us {
        let confirm_present = confirm_lower.starts_with("open ");
        let cancel_present = cancel_lower.trim() == "cancel";
        return Some(ExternalAppPromptClassification {
            locale: PromptLocale::EnUs,
            confirm_button_present: confirm_present,
            cancel_button_present: cancel_present,
            scheme_mentioned,
        });
    }

    None
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppHandoffBinding {
    pub connection_id: String,
    pub session_id: String,
    pub browser_process_id: u32,
    pub browser_window_handle: u64,
    pub fixture_origin: String,
    pub uri_scheme: String,
    pub expected_handler_id: String,
    pub expected_handler_sha256: String,
    pub browser_integrity: ProcessIntegrityLevel,
    pub handler_integrity: ProcessIntegrityLevel,
}

impl ExternalAppHandoffBinding {
    pub fn validate(&self) -> Result<(), ExternalAppContractError> {
        validate_opaque_id(&self.connection_id, MAX_BOUND_ID_CHARS)?;
        validate_opaque_id(&self.session_id, MAX_BOUND_ID_CHARS)?;
        validate_opaque_id(&self.expected_handler_id, MAX_BOUND_ID_CHARS)?;
        if self.browser_process_id == 0 || self.browser_window_handle == 0 {
            return Err(ExternalAppContractError::InvalidBinding);
        }
        validate_origin(&self.fixture_origin)?;
        validate_scheme(&self.uri_scheme)?;
        validate_sha256_hex(&self.expected_handler_sha256)?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandlerProbeSnapshot {
    pub handler_present: bool,
    pub handler_id: String,
    pub handler_sha256: String,
    pub handler_integrity: ProcessIntegrityLevel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppPromptObservation {
    pub browser_process_id: u32,
    pub browser_window_handle: u64,
    pub fixture_origin: String,
    pub uri_scheme: String,
    pub observation_generation: u64,
    pub classification: ExternalAppPromptClassification,
    pub overlay_state: OverlayState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppConfirmationInput {
    pub observation_generation: u64,
    pub consent_state: ConsentState,
    pub overlay_state: OverlayState,
    pub handler_snapshot: HandlerProbeSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppDeliveryEvidence {
    pub handler_id: String,
    pub handler_sha256: String,
    pub ack_observed: bool,
    pub ack_matches_nonce: bool,
    pub launched_new_process: Option<bool>,
    pub delivered_process_id: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppHandoffReceipt {
    pub schema: String,
    pub outcome: ExternalAppHandoffOutcome,
    pub phases: ExternalAppHandoffPhases,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locale: Option<PromptLocale>,
    pub overlay_state: OverlayState,
    pub integrity_verified: bool,
    pub consent_state: ConsentState,
    pub additional_input_sent: bool,
    pub retry_blocked_after_confirmation: bool,
    pub resumed_after_operator_intervention: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal_reason: Option<ExternalAppRefusalReason>,
    pub observation_generation: u64,
    pub redaction_applied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAppHandoffErrorSummary {
    pub schema: String,
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ExternalAppRefusalReason>,
    pub phases: ExternalAppHandoffPhases,
    pub additional_input_sent: bool,
    pub retry_blocked_after_confirmation: bool,
    pub redaction_applied: bool,
}

#[derive(Clone, Debug)]
pub struct ExternalAppHandoffSession {
    binding: ExternalAppHandoffBinding,
    phases: ExternalAppHandoffPhases,
    locale: Option<PromptLocale>,
    overlay_state: OverlayState,
    consent_state: ConsentState,
    integrity_verified: bool,
    latest_observation_generation: u64,
    paused_at_generation: Option<u64>,
    resumed_after_operator_intervention: bool,
    retry_blocked_after_confirmation: bool,
    last_refusal: Option<ExternalAppRefusalReason>,
    last_outcome: ExternalAppHandoffOutcome,
    last_additional_input_sent: bool,
}

impl ExternalAppHandoffSession {
    pub fn new(binding: ExternalAppHandoffBinding) -> Result<Self, ExternalAppContractError> {
        binding.validate()?;
        let integrity_verified = binding
            .browser_integrity
            .matches_ordinary(binding.handler_integrity);
        Ok(Self {
            binding,
            phases: ExternalAppHandoffPhases::default(),
            locale: None,
            overlay_state: OverlayState::Clear,
            consent_state: ConsentState::Missing,
            integrity_verified,
            latest_observation_generation: 0,
            paused_at_generation: None,
            resumed_after_operator_intervention: false,
            retry_blocked_after_confirmation: false,
            last_refusal: None,
            last_outcome: ExternalAppHandoffOutcome::Unresolved,
            last_additional_input_sent: false,
        })
    }

    pub fn record_web_click(
        &mut self,
        browser_process_id: u32,
        browser_window_handle: u64,
        origin: &str,
        scheme: &str,
    ) -> Result<(), ExternalAppRefusalReason> {
        if self.phases.delivery_status.is_confirmed() {
            self.last_additional_input_sent = false;
            self.retry_blocked_after_confirmation = true;
            self.last_refusal = Some(ExternalAppRefusalReason::AlreadyDelivered);
            self.last_outcome = ExternalAppHandoffOutcome::Refused;
            return Err(ExternalAppRefusalReason::AlreadyDelivered);
        }
        if browser_process_id != self.binding.browser_process_id
            || browser_window_handle != self.binding.browser_window_handle
        {
            return self.refuse(ExternalAppRefusalReason::BrowserBindingChanged);
        }
        if origin != self.binding.fixture_origin || scheme != self.binding.uri_scheme {
            return self.refuse(ExternalAppRefusalReason::OriginOrSchemeMismatch);
        }
        self.phases.web_click_delivered = true;
        self.last_additional_input_sent = true;
        self.last_refusal = None;
        self.last_outcome = ExternalAppHandoffOutcome::Unresolved;
        Ok(())
    }

    pub fn observe_native_prompt(
        &mut self,
        observation: &ExternalAppPromptObservation,
    ) -> Result<(), ExternalAppRefusalReason> {
        if self.phases.delivery_status.is_confirmed() {
            self.last_additional_input_sent = false;
            self.retry_blocked_after_confirmation = true;
            self.last_refusal = Some(ExternalAppRefusalReason::AlreadyDelivered);
            self.last_outcome = ExternalAppHandoffOutcome::Refused;
            return Err(ExternalAppRefusalReason::AlreadyDelivered);
        }
        if observation.browser_process_id != self.binding.browser_process_id
            || observation.browser_window_handle != self.binding.browser_window_handle
        {
            return self.refuse(ExternalAppRefusalReason::BrowserBindingChanged);
        }
        if observation.fixture_origin != self.binding.fixture_origin
            || observation.uri_scheme != self.binding.uri_scheme
        {
            return self.refuse(ExternalAppRefusalReason::OriginOrSchemeMismatch);
        }
        if observation.observation_generation == 0
            || observation.observation_generation <= self.latest_observation_generation
        {
            return self.refuse(ExternalAppRefusalReason::StaleObservation);
        }
        if observation.overlay_state == OverlayState::ForeignOccluder {
            self.overlay_state = OverlayState::ForeignOccluder;
            self.paused_at_generation = Some(observation.observation_generation);
            self.latest_observation_generation = observation.observation_generation;
            self.last_additional_input_sent = false;
            self.last_refusal = Some(ExternalAppRefusalReason::ForeignOccluder);
            self.last_outcome = ExternalAppHandoffOutcome::PausedForOperator;
            return Err(ExternalAppRefusalReason::ForeignOccluder);
        }
        self.latest_observation_generation = observation.observation_generation;
        self.overlay_state = observation.overlay_state;
        self.locale = Some(observation.classification.locale);
        self.phases.native_prompt_observed = true;
        self.last_additional_input_sent = false;
        self.last_refusal = None;
        Ok(())
    }

    pub fn confirm_external_app(
        &mut self,
        input: &ExternalAppConfirmationInput,
    ) -> Result<(), ExternalAppRefusalReason> {
        if self.phases.delivery_status.is_confirmed() {
            self.last_additional_input_sent = false;
            self.retry_blocked_after_confirmation = true;
            self.last_refusal = Some(ExternalAppRefusalReason::AlreadyDelivered);
            self.last_outcome = ExternalAppHandoffOutcome::Refused;
            return Err(ExternalAppRefusalReason::AlreadyDelivered);
        }
        if !self.phases.native_prompt_observed || self.latest_observation_generation == 0 {
            return self.refuse(ExternalAppRefusalReason::PromptNotObserved);
        }
        if input.observation_generation != self.latest_observation_generation {
            return self.refuse(ExternalAppRefusalReason::StaleObservation);
        }
        if let Some(paused_gen) = self.paused_at_generation
            && input.observation_generation <= paused_gen
        {
            return self.refuse(ExternalAppRefusalReason::StaleObservation);
        }
        self.overlay_state = input.overlay_state;
        if input.overlay_state == OverlayState::ForeignOccluder {
            self.paused_at_generation = Some(input.observation_generation);
            return self.pause_with(ExternalAppRefusalReason::ForeignOccluder);
        }
        self.consent_state = input.consent_state;
        match input.consent_state {
            ConsentState::Denied => {
                self.paused_at_generation = Some(input.observation_generation);
                return self.refuse(ExternalAppRefusalReason::ConsentDenied);
            }
            ConsentState::Missing => {
                self.paused_at_generation = Some(input.observation_generation);
                return self.refuse(ExternalAppRefusalReason::ConsentMissing);
            }
            ConsentState::Granted => {}
        }
        if !input.handler_snapshot.handler_present {
            self.paused_at_generation = Some(input.observation_generation);
            return self.pause_with(ExternalAppRefusalReason::HandlerMissing);
        }
        if input.handler_snapshot.handler_id != self.binding.expected_handler_id
            || input.handler_snapshot.handler_sha256 != self.binding.expected_handler_sha256
        {
            self.paused_at_generation = Some(input.observation_generation);
            return self.pause_with(ExternalAppRefusalReason::HandlerIdentityMismatch);
        }
        let integrity_ok = self
            .binding
            .browser_integrity
            .matches_ordinary(input.handler_snapshot.handler_integrity);
        self.integrity_verified = integrity_ok;
        if !integrity_ok {
            self.paused_at_generation = Some(input.observation_generation);
            return self.refuse(ExternalAppRefusalReason::IntegrityMismatch);
        }
        self.phases.confirmation_dispatched = true;
        self.phases.delivery_status = ExternalAppDeliveryStatus::UnresolvedInferred;
        self.last_additional_input_sent = true;
        self.last_refusal = None;
        self.last_outcome = ExternalAppHandoffOutcome::Unresolved;
        Ok(())
    }

    pub fn resume_with_fresh_evidence(
        &mut self,
        fresh_observation: &ExternalAppPromptObservation,
        fresh_handler: &HandlerProbeSnapshot,
    ) -> Result<(), ExternalAppRefusalReason> {
        let Some(paused_gen) = self.paused_at_generation else {
            return Err(ExternalAppRefusalReason::StaleObservation);
        };
        if fresh_observation.observation_generation <= paused_gen {
            return self.refuse(ExternalAppRefusalReason::StaleObservation);
        }
        if !fresh_handler.handler_present {
            return self.refuse(ExternalAppRefusalReason::HandlerMissing);
        }
        if fresh_handler.handler_id != self.binding.expected_handler_id
            || fresh_handler.handler_sha256 != self.binding.expected_handler_sha256
        {
            return self.refuse(ExternalAppRefusalReason::HandlerIdentityMismatch);
        }
        if !self
            .binding
            .browser_integrity
            .matches_ordinary(fresh_handler.handler_integrity)
        {
            self.integrity_verified = false;
            return self.refuse(ExternalAppRefusalReason::IntegrityMismatch);
        }
        self.observe_native_prompt(fresh_observation)?;
        self.integrity_verified = true;
        self.paused_at_generation = None;
        self.resumed_after_operator_intervention = true;
        self.last_additional_input_sent = false;
        self.last_refusal = None;
        self.last_outcome = ExternalAppHandoffOutcome::Unresolved;
        Ok(())
    }

    pub fn record_delivery_evidence(
        &mut self,
        evidence: &ExternalAppDeliveryEvidence,
    ) -> ExternalAppDeliveryStatus {
        if !self.phases.confirmation_dispatched {
            self.phases.delivery_status = ExternalAppDeliveryStatus::NotAttempted;
            self.last_outcome = ExternalAppHandoffOutcome::Refused;
            return self.phases.delivery_status;
        }
        if evidence.handler_id != self.binding.expected_handler_id
            || evidence.handler_sha256 != self.binding.expected_handler_sha256
        {
            self.phases.delivery_status = ExternalAppDeliveryStatus::UnresolvedInferred;
            self.last_refusal = Some(ExternalAppRefusalReason::HandlerIdentityMismatch);
            self.last_outcome = ExternalAppHandoffOutcome::Unresolved;
            self.last_additional_input_sent = false;
            return self.phases.delivery_status;
        }
        if evidence.ack_observed
            && evidence.ack_matches_nonce
            && evidence.delivered_process_id.is_some_and(|pid| pid != 0)
        {
            let status = match evidence.launched_new_process {
                Some(true) => ExternalAppDeliveryStatus::ConfirmedColdLaunch,
                Some(false) => ExternalAppDeliveryStatus::ConfirmedWarmInstance,
                None => ExternalAppDeliveryStatus::UnresolvedInferred,
            };
            self.phases.delivery_status = status;
            self.last_additional_input_sent = false;
            if status.is_confirmed() {
                self.last_refusal = None;
                self.last_outcome = ExternalAppHandoffOutcome::Confirmed;
            } else {
                self.last_outcome = ExternalAppHandoffOutcome::Unresolved;
            }
            return status;
        }
        self.phases.delivery_status = ExternalAppDeliveryStatus::UnresolvedInferred;
        self.last_additional_input_sent = false;
        self.last_outcome = ExternalAppHandoffOutcome::Unresolved;
        self.phases.delivery_status
    }

    #[must_use]
    pub fn redact_and_export(&self) -> ExternalAppHandoffReceipt {
        ExternalAppHandoffReceipt {
            schema: EXTERNAL_APP_HANDOFF_RECEIPT_SCHEMA.to_owned(),
            outcome: self.last_outcome,
            phases: self.phases,
            locale: self.locale,
            overlay_state: self.overlay_state,
            integrity_verified: self.integrity_verified,
            consent_state: self.consent_state,
            additional_input_sent: self.last_additional_input_sent,
            retry_blocked_after_confirmation: self.retry_blocked_after_confirmation,
            resumed_after_operator_intervention: self.resumed_after_operator_intervention,
            refusal_reason: self.last_refusal,
            observation_generation: self.latest_observation_generation,
            redaction_applied: true,
        }
    }

    #[must_use]
    pub fn error_summary(&self) -> ExternalAppHandoffErrorSummary {
        let code = match self.last_refusal {
            Some(ExternalAppRefusalReason::ForeignOccluder) => "target_occluded",
            Some(ExternalAppRefusalReason::StaleObservation) => "stale_observation",
            Some(
                ExternalAppRefusalReason::HandlerMissing
                | ExternalAppRefusalReason::HandlerIdentityMismatch,
            ) => "handler_unavailable",
            Some(ExternalAppRefusalReason::IntegrityMismatch) => "integrity_mismatch",
            Some(
                ExternalAppRefusalReason::ConsentDenied | ExternalAppRefusalReason::ConsentMissing,
            ) => "consent_required",
            Some(
                ExternalAppRefusalReason::BrowserBindingChanged
                | ExternalAppRefusalReason::OriginOrSchemeMismatch,
            ) => "invalid_target",
            Some(ExternalAppRefusalReason::AlreadyDelivered) => "already_delivered",
            Some(ExternalAppRefusalReason::PromptNotObserved) => "prompt_not_observed",
            None if self.phases.delivery_status
                == ExternalAppDeliveryStatus::UnresolvedInferred =>
            {
                "delivery_unresolved_inferred"
            }
            None => "ok",
        };
        ExternalAppHandoffErrorSummary {
            schema: EXTERNAL_APP_HANDOFF_RECEIPT_SCHEMA.to_owned(),
            code,
            reason: self.last_refusal,
            phases: self.phases,
            additional_input_sent: self.last_additional_input_sent,
            retry_blocked_after_confirmation: self.retry_blocked_after_confirmation,
            redaction_applied: true,
        }
    }

    fn refuse(&mut self, reason: ExternalAppRefusalReason) -> Result<(), ExternalAppRefusalReason> {
        self.last_additional_input_sent = false;
        self.last_refusal = Some(reason);
        self.last_outcome = ExternalAppHandoffOutcome::Refused;
        Err(reason)
    }

    fn pause_with(
        &mut self,
        reason: ExternalAppRefusalReason,
    ) -> Result<(), ExternalAppRefusalReason> {
        self.last_additional_input_sent = false;
        self.last_refusal = Some(reason);
        self.last_outcome = ExternalAppHandoffOutcome::PausedForOperator;
        Err(reason)
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum ExternalAppContractError {
    #[error("external-app binding is missing or contains invalid IDs")]
    InvalidBinding,
    #[error("external-app fixture origin must be an http:// or https:// URL without query/path")]
    InvalidOrigin,
    #[error("external-app URI scheme is empty or malformed")]
    InvalidScheme,
    #[error("external-app handler SHA-256 must be 64 lowercase hex characters")]
    InvalidHandlerDigest,
}

fn validate_opaque_id(value: &str, max_chars: usize) -> Result<(), ExternalAppContractError> {
    if value.is_empty()
        || value.chars().count() > max_chars
        || value.contains('\0')
        || value.contains('\\')
        || value.contains('/')
        || value.contains('?')
    {
        return Err(ExternalAppContractError::InvalidBinding);
    }
    Ok(())
}

fn validate_origin(origin: &str) -> Result<(), ExternalAppContractError> {
    if origin.is_empty() || origin.chars().count() > MAX_ORIGIN_CHARS || origin.contains('?') {
        return Err(ExternalAppContractError::InvalidOrigin);
    }
    let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return Err(ExternalAppContractError::InvalidOrigin);
    };
    if rest.is_empty() || rest.contains('/') || rest.contains('@') {
        return Err(ExternalAppContractError::InvalidOrigin);
    }
    Ok(())
}

fn validate_scheme(scheme: &str) -> Result<(), ExternalAppContractError> {
    if scheme.is_empty() || scheme.chars().count() > MAX_SCHEME_CHARS {
        return Err(ExternalAppContractError::InvalidScheme);
    }
    let mut chars = scheme.chars();
    let first = chars
        .next()
        .ok_or(ExternalAppContractError::InvalidScheme)?;
    if !first.is_ascii_lowercase() {
        return Err(ExternalAppContractError::InvalidScheme);
    }
    if !chars
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.'))
    {
        return Err(ExternalAppContractError::InvalidScheme);
    }
    Ok(())
}

fn validate_sha256_hex(digest: &str) -> Result<(), ExternalAppContractError> {
    if digest.len() != 64
        || !digest
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
    {
        return Err(ExternalAppContractError::InvalidHandlerDigest);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
