#![forbid(unsafe_code)]
//! Read-only, product-neutral scoped observation and context event primitives.
//!
//! This module has no Desktop, driver, model, scheduler, event bus, or global
//! capture dependencies. It normalizes capability-scoped source identity,
//! generation fencing, deterministic event keys, bounded typed payloads, and
//! change/occurrence filtering.
//!
//! An observation never grants input authority or infers user intent.
//! Explicit stop, generation replacement, and revoked authorization invalidate
//! pending observations for that subscription.

use std::borrow::Cow;
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Capability identifier advertised by consumers/providers implementing this contract.
pub const SCOPED_PERCEPTION_CAPABILITY: &str = "scoped_perception_events_v1";

/// Maximum character length for a session/source identifier.
pub const MAX_SOURCE_ID_CHARS: usize = 128;

/// Maximum character length for a normalized event key.
///
/// Must fit the worst-case `occurrence_event_key` length:
/// `occ:` (4) + `session_id` (128) + `:` (1) + `u32::MAX` (10) + `:` (1) +
/// `u64::MAX` (20) + `:g` (2) + `u64::MAX` (20) + `:` (1) + `occurrence_id` (128) = 315.
pub const MAX_EVENT_KEY_CHARS: usize = 384;

/// Maximum character length for an occurrence identifier.
pub const MAX_OCCURRENCE_ID_CHARS: usize = 128;

/// Maximum JSON-encoded payload size in bytes for one bounded observation.
pub const MAX_PAYLOAD_BYTES: usize = 4_096;

/// Maximum number of recent occurrence IDs retained per filter for deduplication.
pub const MAX_TRACKED_OCCURRENCE_IDS: usize = 256;

/// Compiled capability description queryable without a Desktop or agent runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedPerceptionCapabilities {
    pub capability: Cow<'static, str>,
    pub contract_version: u32,
    pub read_only: bool,
    pub grants_input_authority: bool,
    pub infers_user_intent: bool,
    pub supports_state_change_filter: bool,
    pub supports_occurrence_events: bool,
    pub supports_resync_rejection: bool,
    pub supports_explicit_stop_invalidation: bool,
    pub supports_generation_fencing: bool,
    pub supports_revocation_invalidation: bool,
    pub optional_local_ipc_transport: bool,
    pub max_payload_bytes: usize,
}

/// Return the compiled capabilities of this standalone perception contract.
#[must_use]
pub const fn compiled_capabilities() -> ScopedPerceptionCapabilities {
    ScopedPerceptionCapabilities {
        capability: Cow::Borrowed(SCOPED_PERCEPTION_CAPABILITY),
        contract_version: 1,
        read_only: true,
        grants_input_authority: false,
        infers_user_intent: false,
        supports_state_change_filter: true,
        supports_occurrence_events: true,
        supports_resync_rejection: true,
        supports_explicit_stop_invalidation: true,
        supports_generation_fencing: true,
        supports_revocation_invalidation: true,
        optional_local_ipc_transport: false,
        max_payload_bytes: MAX_PAYLOAD_BYTES,
    }
}

/// Errors produced when validating or projecting scoped perception events.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ScopedPerceptionError {
    #[error("source session_id must be 1..={MAX_SOURCE_ID_CHARS} non-empty characters")]
    InvalidSourceId,
    #[error("target process_id and window_handle must be non-zero")]
    InvalidTargetBinding,
    #[error("source generation must be non-zero")]
    InvalidGeneration,
    #[error("event key must be 1..={MAX_EVENT_KEY_CHARS} non-empty characters")]
    InvalidEventKey,
    #[error("occurrence id must be 1..={MAX_OCCURRENCE_ID_CHARS} non-empty characters")]
    InvalidOccurrenceId,
    #[error("payload size {actual} bytes exceeds maximum {max} bytes")]
    PayloadTooLarge { actual: usize, max: usize },
    #[error("source reported resync_required; establish a fresh baseline before publishing")]
    ResyncRequired,
    #[error("page mixes incompatible input and target identities")]
    MixedTarget,
    #[error("source authorization has been revoked")]
    AuthorityRevoked,
    #[error("source subscription has been explicitly stopped")]
    Stopped,
    #[error("failed to encode bounded observation payload: {0}")]
    Serialization(String),
}

/// Normalized capability-scoped source identity for a window-scoped target.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PerceptionSourceId {
    pub session_id: String,
    pub process_id: u32,
    pub window_handle: u64,
}

impl PerceptionSourceId {
    /// Construct and validate a source identity.
    pub fn new(
        session_id: impl Into<String>,
        process_id: u32,
        window_handle: u64,
    ) -> Result<Self, ScopedPerceptionError> {
        let session_id = session_id.into();
        if !is_bounded_non_empty(&session_id, MAX_SOURCE_ID_CHARS) {
            return Err(ScopedPerceptionError::InvalidSourceId);
        }
        if process_id == 0 || window_handle == 0 {
            return Err(ScopedPerceptionError::InvalidTargetBinding);
        }
        Ok(Self {
            session_id,
            process_id,
            window_handle,
        })
    }

    /// Deterministic canonical key for embedding in event keys.
    #[must_use]
    pub fn canonical_key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.session_id, self.process_id, self.window_handle
        )
    }
}

/// Authorization lifecycle state supplied by the owning authority boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerceptionAuthorityState {
    Authorized,
    Revoked,
    Stopped,
}

/// Scope binding a source identity to a monotonically fenced generation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PerceptionScope<S> {
    pub source: S,
    pub generation: u64,
}

impl<S> PerceptionScope<S> {
    /// Construct a scope, rejecting a zero generation.
    pub fn new(source: S, generation: u64) -> Result<Self, ScopedPerceptionError> {
        if generation == 0 {
            return Err(ScopedPerceptionError::InvalidGeneration);
        }
        Ok(Self { source, generation })
    }
}

/// Distinguishes state snapshots (eligible for change filtering) from discrete
/// occurrence events (which must not be state-collapsed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerceptionEventKind {
    StateSnapshot,
    Occurrence,
}

/// Read-only normalized observation carrying scope, event key, cursor,
/// timestamp metadata, kind, and a bounded typed payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedObservation<S, T> {
    pub scope: PerceptionScope<S>,
    pub event_key: String,
    pub sequence: u64,
    pub observed_at_ms: u64,
    pub kind: PerceptionEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence_id: Option<String>,
    pub payload: T,
}

impl<S, T: Serialize> ScopedObservation<S, T> {
    /// Construct a bounded state snapshot observation.
    pub fn new_state(
        scope: PerceptionScope<S>,
        event_key: impl Into<String>,
        sequence: u64,
        observed_at_ms: u64,
        payload: T,
    ) -> Result<Self, ScopedPerceptionError> {
        if scope.generation == 0 {
            return Err(ScopedPerceptionError::InvalidGeneration);
        }
        let event_key = event_key.into();
        if !is_bounded_non_empty(&event_key, MAX_EVENT_KEY_CHARS) {
            return Err(ScopedPerceptionError::InvalidEventKey);
        }
        validate_payload_size(&payload)?;
        Ok(Self {
            scope,
            event_key,
            sequence,
            observed_at_ms,
            kind: PerceptionEventKind::StateSnapshot,
            occurrence_id: None,
            payload,
        })
    }

    /// Construct a bounded occurrence observation preserving distinct occurrence identity.
    pub fn new_occurrence(
        scope: PerceptionScope<S>,
        event_key: impl Into<String>,
        occurrence_id: impl Into<String>,
        sequence: u64,
        observed_at_ms: u64,
        payload: T,
    ) -> Result<Self, ScopedPerceptionError> {
        if scope.generation == 0 {
            return Err(ScopedPerceptionError::InvalidGeneration);
        }
        let event_key = event_key.into();
        if !is_bounded_non_empty(&event_key, MAX_EVENT_KEY_CHARS) {
            return Err(ScopedPerceptionError::InvalidEventKey);
        }
        let occurrence_id = occurrence_id.into();
        if !is_bounded_non_empty(&occurrence_id, MAX_OCCURRENCE_ID_CHARS) {
            return Err(ScopedPerceptionError::InvalidOccurrenceId);
        }
        validate_payload_size(&payload)?;
        Ok(Self {
            scope,
            event_key,
            sequence,
            observed_at_ms,
            kind: PerceptionEventKind::Occurrence,
            occurrence_id: Some(occurrence_id),
            payload,
        })
    }
}

/// Deterministic state event key derived from source key, generation, and sequence.
#[must_use]
pub fn state_event_key(source_key: &str, generation: u64, sequence: u64) -> String {
    format!("state:{source_key}:g{generation}:s{sequence}")
}

/// Deterministic occurrence event key preserving distinct occurrence identity.
#[must_use]
pub fn occurrence_event_key(source_key: &str, generation: u64, occurrence_id: &str) -> String {
    format!("occ:{source_key}:g{generation}:{occurrence_id}")
}

/// Decision returned by [`ScopedChangeFilter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterDecision {
    Baseline,
    Unchanged,
    Changed,
    Occurrence,
    DuplicateOccurrence,
    StaleOrReplay,
    WrongScope,
    WrongKind,
    MissingOccurrenceId,
    Revoked,
    Stopped,
}

impl FilterDecision {
    /// Whether this decision represents a newly publishable observation.
    #[must_use]
    pub const fn emits_observation(self) -> bool {
        matches!(self, Self::Changed | Self::Occurrence)
    }

    /// Whether the observation was rejected by scope, kind, or authority checks.
    #[must_use]
    pub const fn is_rejected(self) -> bool {
        matches!(
            self,
            Self::WrongScope
                | Self::WrongKind
                | Self::MissingOccurrenceId
                | Self::Revoked
                | Self::Stopped
        )
    }
}

/// Per-subscription read-only filter for scoped state snapshots and distinct
/// occurrence events.
///
/// State snapshots are compared using `T: Eq` against the latest accepted
/// state for the same scope and strictly advancing `sequence` cursor; timestamps
/// are treated as metadata only. Occurrence events are never state-collapsed;
/// only duplicate `occurrence_id`s within the bounded recent window are dropped.
pub struct ScopedChangeFilter<S, T> {
    scope: PerceptionScope<S>,
    last_state: Option<(u64, T)>,
    seen_occurrences: VecDeque<String>,
    max_tracked_occurrences: usize,
    authority: PerceptionAuthorityState,
}

impl<S: Eq, T: Eq + Clone> ScopedChangeFilter<S, T> {
    /// Construct a new active filter for an authorized scope.
    pub fn new(scope: PerceptionScope<S>) -> Result<Self, ScopedPerceptionError> {
        if scope.generation == 0 {
            return Err(ScopedPerceptionError::InvalidGeneration);
        }
        Ok(Self {
            scope,
            last_state: None,
            seen_occurrences: VecDeque::new(),
            max_tracked_occurrences: MAX_TRACKED_OCCURRENCE_IDS,
            authority: PerceptionAuthorityState::Authorized,
        })
    }

    /// Borrow the bound scope.
    #[must_use]
    pub const fn scope(&self) -> &PerceptionScope<S> {
        &self.scope
    }

    /// Current authority state of this subscription.
    #[must_use]
    pub const fn authority_state(&self) -> PerceptionAuthorityState {
        self.authority
    }

    /// Whether this filter still accepts observations.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        matches!(self.authority, PerceptionAuthorityState::Authorized)
    }

    /// Terminal stop: clears baseline and occurrence window immediately.
    pub fn stop(&mut self) {
        self.authority = PerceptionAuthorityState::Stopped;
        self.last_state = None;
        self.seen_occurrences.clear();
    }

    /// Terminal revocation: clears baseline and occurrence window immediately.
    pub fn revoke(&mut self) {
        self.authority = PerceptionAuthorityState::Revoked;
        self.last_state = None;
        self.seen_occurrences.clear();
    }

    /// Evaluate a state snapshot observation without mutating authority.
    pub fn observe_state(&mut self, sample: &ScopedObservation<S, T>) -> FilterDecision {
        if let Some(decision) = self.check_authority_and_scope(&sample.scope) {
            return decision;
        }
        if sample.kind != PerceptionEventKind::StateSnapshot {
            return FilterDecision::WrongKind;
        }

        let Some((last_seq, last_state)) = &mut self.last_state else {
            self.last_state = Some((sample.sequence, sample.payload.clone()));
            return FilterDecision::Baseline;
        };
        if sample.sequence <= *last_seq {
            return FilterDecision::StaleOrReplay;
        }
        *last_seq = sample.sequence;
        if sample.payload == *last_state {
            FilterDecision::Unchanged
        } else {
            *last_state = sample.payload.clone();
            FilterDecision::Changed
        }
    }

    /// Evaluate a discrete occurrence observation without state-collapsing
    /// distinct occurrence IDs (e.g., render completions with distinct IDs).
    pub fn observe_occurrence(&mut self, event: &ScopedObservation<S, T>) -> FilterDecision {
        if let Some(decision) = self.check_authority_and_scope(&event.scope) {
            return decision;
        }
        if event.kind != PerceptionEventKind::Occurrence {
            return FilterDecision::WrongKind;
        }
        let Some(occ_id) = event.occurrence_id.as_deref() else {
            return FilterDecision::MissingOccurrenceId;
        };
        if !is_bounded_non_empty(occ_id, MAX_OCCURRENCE_ID_CHARS) {
            return FilterDecision::MissingOccurrenceId;
        }
        if self.seen_occurrences.iter().any(|seen| seen == occ_id) {
            return FilterDecision::DuplicateOccurrence;
        }
        self.seen_occurrences.push_back(occ_id.to_owned());
        while self.seen_occurrences.len() > self.max_tracked_occurrences {
            self.seen_occurrences.pop_front();
        }
        FilterDecision::Occurrence
    }

    fn check_authority_and_scope(&self, scope: &PerceptionScope<S>) -> Option<FilterDecision> {
        match self.authority {
            PerceptionAuthorityState::Stopped => return Some(FilterDecision::Stopped),
            PerceptionAuthorityState::Revoked => return Some(FilterDecision::Revoked),
            PerceptionAuthorityState::Authorized => {}
        }
        if scope != &self.scope {
            return Some(FilterDecision::WrongScope);
        }
        None
    }
}

/// Optional local transport sink trait. Implementations may forward validated
/// observations over an existing local transport (such as `ipckit` EventBus)
/// without adding transport dependencies to this contract crate.
pub trait ScopedObservationSink<S, T> {
    fn publish(
        &mut self,
        observation: &ScopedObservation<S, T>,
    ) -> Result<(), ScopedPerceptionError>;
}

fn is_bounded_non_empty(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max_chars
}

fn validate_payload_size<T: Serialize>(payload: &T) -> Result<(), ScopedPerceptionError> {
    let encoded = serde_json::to_vec(payload)
        .map_err(|err| ScopedPerceptionError::Serialization(err.to_string()))?;
    if encoded.len() > MAX_PAYLOAD_BYTES {
        return Err(ScopedPerceptionError::PayloadTooLarge {
            actual: encoded.len(),
            max: MAX_PAYLOAD_BYTES,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
