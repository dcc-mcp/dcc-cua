//! Adapter projecting real `dcc-cua-core` session event pages and envelopes
//! into the standalone, read-only `dcc-cua-protocol::scoped_perception` contract.
//!
//! No input authority is granted, no raw keyboard input or pixels are copied,
//! and no background recording or global hooks are installed.

use serde::{Deserialize, Serialize};

pub use dcc_cua_protocol::scoped_perception::{
    FilterDecision, MAX_EVENT_KEY_CHARS, MAX_OCCURRENCE_ID_CHARS, MAX_PAYLOAD_BYTES,
    MAX_SOURCE_ID_CHARS, MAX_TRACKED_OCCURRENCE_IDS, PerceptionAuthorityState, PerceptionEventKind,
    PerceptionScope, PerceptionSourceId, SCOPED_PERCEPTION_CAPABILITY, ScopedChangeFilter,
    ScopedObservation, ScopedObservationSink, ScopedPerceptionCapabilities, ScopedPerceptionError,
    compiled_capabilities, occurrence_event_key, state_event_key,
};

use crate::{
    ComputerUseInputStatus, ComputerUseInputTarget, ComputerUseSessionEventEnvelope,
    ComputerUseSessionEventKind, ComputerUseSessionEventsPage, ComputerUseSessionTargetEventKind,
    ComputerUseTargetStatus,
};

/// Bounded semantic projection of a session target page.
///
/// Diagnostic text, raw input, pixels, and timestamps are intentionally
/// excluded so change detection compares semantic state only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticTargetState {
    pub readiness: ComputerUseInputStatus,
    pub status: ComputerUseTargetStatus,
    pub visible: bool,
    pub minimized: bool,
    pub foreground: bool,
}

/// Convert a CUA target binding into a validated normalized source identity.
pub fn source_id_from_target(
    target: &ComputerUseInputTarget,
) -> Result<PerceptionSourceId, ScopedPerceptionError> {
    PerceptionSourceId::new(
        target.session_id.clone(),
        target.process_id,
        target.window_handle,
    )
}

/// Construct a read-only [`ScopedChangeFilter`] bound to an exact authorized
/// CUA target and generation.
pub fn create_page_filter(
    authorized_target: &ComputerUseInputTarget,
    authorized_generation: u64,
) -> Result<ScopedChangeFilter<PerceptionSourceId, SemanticTargetState>, ScopedPerceptionError> {
    let source = source_id_from_target(authorized_target)?;
    let scope = PerceptionScope::new(source, authorized_generation)?;
    ScopedChangeFilter::new(scope)
}

/// Project a [`ComputerUseSessionEventsPage`] into a normalized read-only
/// state observation using `page.latest_sequence` as the authoritative cursor.
///
/// Rejects stopped/revoked authority, `resync_required` pages, and pages whose
/// `current_state.target` and `current_target_state.target` do not match.
pub fn project_session_events_page(
    page: &ComputerUseSessionEventsPage,
    authorized_generation: u64,
    authority: PerceptionAuthorityState,
) -> Result<ScopedObservation<PerceptionSourceId, SemanticTargetState>, ScopedPerceptionError> {
    check_authority(authority)?;
    if page.resync_required {
        return Err(ScopedPerceptionError::ResyncRequired);
    }
    if page.current_state.target != page.current_target_state.target {
        return Err(ScopedPerceptionError::MixedTarget);
    }
    let source = source_id_from_target(&page.current_state.target)?;
    let event_key = state_event_key(
        &source.canonical_key(),
        authorized_generation,
        page.latest_sequence,
    );
    let scope = PerceptionScope::new(source, authorized_generation)?;
    let observed_at_ms = page
        .current_state
        .observed_at
        .max(page.current_target_state.observed_at);
    let payload = SemanticTargetState {
        readiness: page.current_state.status,
        status: page.current_target_state.status,
        visible: page.current_target_state.visible,
        minimized: page.current_target_state.minimized,
        foreground: page.current_target_state.foreground,
    };
    ScopedObservation::new_state(
        scope,
        event_key,
        page.latest_sequence,
        observed_at_ms,
        payload,
    )
}

/// Project a discrete [`ComputerUseSessionEventEnvelope`] into a normalized
/// occurrence observation without collapsing distinct occurrence identities.
pub fn project_session_event_envelope(
    envelope: &ComputerUseSessionEventEnvelope,
    authorized_target: &ComputerUseInputTarget,
    authorized_generation: u64,
    authority: PerceptionAuthorityState,
) -> Result<ScopedObservation<PerceptionSourceId, String>, ScopedPerceptionError> {
    check_authority(authority)?;
    let (target, sequence, observed_at_ms, kind_label) = match envelope {
        ComputerUseSessionEventEnvelope::Input(event) => (
            &event.current.target,
            event.sequence,
            event.current.observed_at,
            match event.kind {
                ComputerUseSessionEventKind::InputSuspended => "input_suspended",
                ComputerUseSessionEventKind::InputResumed => "input_resumed",
            },
        ),
        ComputerUseSessionEventEnvelope::Target(event) => (
            &event.current.target,
            event.sequence,
            event.current.observed_at,
            match event.kind {
                ComputerUseSessionTargetEventKind::TargetMinimized => "target_minimized",
                ComputerUseSessionTargetEventKind::TargetRestored => "target_restored",
                ComputerUseSessionTargetEventKind::TargetUnavailable => "target_unavailable",
                ComputerUseSessionTargetEventKind::TargetAvailable => "target_available",
                ComputerUseSessionTargetEventKind::TargetForegroundLost => "target_foreground_lost",
                ComputerUseSessionTargetEventKind::TargetForegroundRestored => {
                    "target_foreground_restored"
                }
            },
        ),
    };
    if target != authorized_target {
        return Err(ScopedPerceptionError::MixedTarget);
    }
    let source = source_id_from_target(target)?;
    let occurrence_id = format!("{kind_label}:s{sequence}");
    let event_key = occurrence_event_key(
        &source.canonical_key(),
        authorized_generation,
        &occurrence_id,
    );
    let scope = PerceptionScope::new(source, authorized_generation)?;
    ScopedObservation::new_occurrence(
        scope,
        event_key,
        occurrence_id,
        sequence,
        observed_at_ms,
        kind_label.to_owned(),
    )
}

const fn check_authority(authority: PerceptionAuthorityState) -> Result<(), ScopedPerceptionError> {
    match authority {
        PerceptionAuthorityState::Authorized => Ok(()),
        PerceptionAuthorityState::Revoked => Err(ScopedPerceptionError::AuthorityRevoked),
        PerceptionAuthorityState::Stopped => Err(ScopedPerceptionError::Stopped),
    }
}

#[cfg(test)]
mod tests;
