//! Separate clock telemetry, per-operation acceptance timers, and prefix/reopen
//! verification for long-running interactive DCC stage execution.
//!
//! Ensures unacknowledged foreground shortcut waits never exhaust the timer
//! budget of a subsequent natively accepted operation, and keeps command
//! acceptance, stage completion, viewport redraw, and OBS frame change clocks
//! strictly independent.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const STAGE_CADENCE_JOURNAL_SCHEMA: &str = "dcc-cua.stage-cadence-journal.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageClockReading {
    pub stage_completed_at_ms: Option<u64>,
    pub viewport_redrawn_at_ms: Option<u64>,
    pub obs_frame_changed_at_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageCadenceSample {
    pub stage_index: u32,
    pub operation_id: String,
    pub geometry_digest: String,
    pub command_accepted_at_ms: u64,
    pub stage_completed_at_ms: Option<u64>,
    pub viewport_redrawn_at_ms: Option<u64>,
    pub obs_frame_changed_at_ms: Option<u64>,
}

impl StageCadenceSample {
    pub fn validate_clocks(&self) -> Result<(), StageCadenceError> {
        if self.operation_id.is_empty() || self.geometry_digest.is_empty() {
            return Err(StageCadenceError::InvalidIdentifier);
        }
        if let Some(completed) = self.stage_completed_at_ms
            && completed < self.command_accepted_at_ms
        {
            return Err(StageCadenceError::ClockRegression);
        }
        if let Some(redrawn) = self.viewport_redrawn_at_ms {
            let floor = self
                .stage_completed_at_ms
                .unwrap_or(self.command_accepted_at_ms);
            if redrawn < floor {
                return Err(StageCadenceError::ClockRegression);
            }
        }
        if let Some(obs) = self.obs_frame_changed_at_ms
            && obs < self.command_accepted_at_ms
        {
            return Err(StageCadenceError::ClockRegression);
        }
        Ok(())
    }

    #[must_use]
    pub fn stage_execution_ms(&self) -> Option<u64> {
        self.stage_completed_at_ms
            .map(|t| t.saturating_sub(self.command_accepted_at_ms))
    }

    #[must_use]
    pub fn viewport_redraw_lag_ms(&self) -> Option<u64> {
        self.viewport_redrawn_at_ms
            .zip(self.stage_completed_at_ms)
            .map(|(redrawn, completed)| redrawn.saturating_sub(completed))
    }

    #[must_use]
    pub fn obs_frame_lag_ms(&self) -> Option<u64> {
        let base = self
            .viewport_redrawn_at_ms
            .or(self.stage_completed_at_ms)
            .unwrap_or(self.command_accepted_at_ms);
        self.obs_frame_changed_at_ms
            .map(|obs| obs.saturating_sub(base))
    }

    #[must_use]
    pub fn total_operation_elapsed_ms(&self) -> Option<u64> {
        let end = self
            .obs_frame_changed_at_ms
            .or(self.viewport_redrawn_at_ms)
            .or(self.stage_completed_at_ms)?;
        Some(end.saturating_sub(self.command_accepted_at_ms))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnacknowledgedShortcutRecord {
    pub attempted_at_ms: u64,
    pub wait_ended_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationTimerLease {
    pub operation_id: String,
    pub stage_index: u32,
    pub accepted_at_ms: u64,
    pub budget_ms: u64,
    pub deadline_at_ms: u64,
}

impl OperationTimerLease {
    #[must_use]
    pub const fn remaining_budget_ms(&self, now_ms: u64) -> u64 {
        self.deadline_at_ms.saturating_sub(now_ms)
    }

    #[must_use]
    pub const fn expired_at(&self, now_ms: u64) -> bool {
        now_ms >= self.deadline_at_ms
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReopenVerification {
    pub expected_part_count: u32,
    pub reopened_part_count: u32,
    pub geometry_digest_matches: bool,
}

impl ReopenVerification {
    #[must_use]
    pub const fn passed(&self) -> bool {
        self.expected_part_count == self.reopened_part_count && self.geometry_digest_matches
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagePrefixComparison {
    pub compared_stages: u32,
    pub matched_prefix_stages: u32,
    pub prefix_matches: bool,
    pub first_mismatch_stage: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCadenceJournal {
    pub schema: String,
    pub document_id: String,
    pub initial_part_count: u32,
    pub expected_total_stages: u32,
    pub interrupt_generation: u64,
    pub foreground_visible: bool,
    pub unacknowledged_shortcuts: Vec<UnacknowledgedShortcutRecord>,
    pub stages: Vec<StageCadenceSample>,
    pub reopen_verification: Option<ReopenVerification>,
}

impl StageCadenceJournal {
    pub fn new(
        document_id: impl Into<String>,
        initial_part_count: u32,
        expected_total_stages: u32,
        interrupt_generation: u64,
    ) -> Result<Self, StageCadenceError> {
        let document_id = document_id.into();
        if document_id.is_empty() || expected_total_stages == 0 {
            return Err(StageCadenceError::InvalidIdentifier);
        }
        Ok(Self {
            schema: STAGE_CADENCE_JOURNAL_SCHEMA.to_owned(),
            document_id,
            initial_part_count,
            expected_total_stages,
            interrupt_generation,
            foreground_visible: true,
            unacknowledged_shortcuts: Vec::new(),
            stages: Vec::new(),
            reopen_verification: None,
        })
    }

    pub fn record_unacknowledged_shortcut(
        &mut self,
        attempted_at_ms: u64,
        wait_ended_at_ms: u64,
    ) -> Result<(), StageCadenceError> {
        if wait_ended_at_ms < attempted_at_ms {
            return Err(StageCadenceError::ClockRegression);
        }
        self.unacknowledged_shortcuts
            .push(UnacknowledgedShortcutRecord {
                attempted_at_ms,
                wait_ended_at_ms,
            });
        Ok(())
    }

    /// Start the timer for an accepted native scene operation at its own
    /// acceptance timestamp, isolated from any earlier shortcut wait.
    pub fn accept_native_operation(
        &self,
        operation_id: impl Into<String>,
        stage_index: u32,
        accepted_at_ms: u64,
        budget_ms: u64,
        current_interrupt_generation: u64,
        foreground_visible: bool,
    ) -> Result<OperationTimerLease, StageCadenceError> {
        let operation_id = operation_id.into();
        if operation_id.is_empty() {
            return Err(StageCadenceError::InvalidIdentifier);
        }
        if current_interrupt_generation != self.interrupt_generation {
            return Err(StageCadenceError::Interrupted);
        }
        if !foreground_visible || !self.foreground_visible {
            return Err(StageCadenceError::ForegroundLost);
        }
        self.check_uncommitted(&operation_id, stage_index)?;
        Ok(OperationTimerLease {
            operation_id,
            stage_index,
            accepted_at_ms,
            budget_ms,
            deadline_at_ms: accepted_at_ms.saturating_add(budget_ms),
        })
    }

    // Use the persisted samples as the only record of committed work. An
    // in-memory index lost during deserialization would allow a second send.
    fn check_uncommitted(
        &self,
        operation_id: &str,
        stage_index: u32,
    ) -> Result<(), StageCadenceError> {
        if !(1..=self.expected_total_stages).contains(&stage_index) {
            return Err(StageCadenceError::StageOutOfRange);
        }
        if self
            .stages
            .iter()
            .any(|stage| stage.operation_id == operation_id || stage.stage_index == stage_index)
        {
            return Err(StageCadenceError::DuplicateDelivery);
        }
        Ok(())
    }

    pub fn record_stage_sample(
        &mut self,
        lease: &OperationTimerLease,
        geometry_digest: impl Into<String>,
        clocks: StageClockReading,
        current_interrupt_generation: u64,
        foreground_visible: bool,
    ) -> Result<(), StageCadenceError> {
        if current_interrupt_generation != self.interrupt_generation {
            return Err(StageCadenceError::Interrupted);
        }
        if !foreground_visible || !self.foreground_visible {
            self.foreground_visible = false;
            return Err(StageCadenceError::ForegroundLost);
        }
        self.check_uncommitted(&lease.operation_id, lease.stage_index)?;
        let sample = StageCadenceSample {
            stage_index: lease.stage_index,
            operation_id: lease.operation_id.clone(),
            geometry_digest: geometry_digest.into(),
            command_accepted_at_ms: lease.accepted_at_ms,
            stage_completed_at_ms: clocks.stage_completed_at_ms,
            viewport_redrawn_at_ms: clocks.viewport_redrawn_at_ms,
            obs_frame_changed_at_ms: clocks.obs_frame_changed_at_ms,
        };
        sample.validate_clocks()?;
        self.reopen_verification = None;
        self.stages.push(sample);
        Ok(())
    }

    pub fn record_reopen_verification(
        &mut self,
        verification: ReopenVerification,
    ) -> Result<(), StageCadenceError> {
        self.reopen_verification = None;
        if !verification.passed() || !self.has_complete_stage_evidence() {
            return Err(StageCadenceError::ReopenMismatch);
        }
        self.reopen_verification = Some(verification);
        Ok(())
    }

    fn has_complete_stage_evidence(&self) -> bool {
        if self.schema != STAGE_CADENCE_JOURNAL_SCHEMA
            || self.document_id.is_empty()
            || !self.foreground_visible
            || self.expected_total_stages == 0
            || self.stages.len() != self.expected_total_stages as usize
        {
            return false;
        }
        let mut operations = BTreeSet::new();
        self.stages.iter().enumerate().all(|(index, stage)| {
            stage.stage_index as usize == index + 1
                && operations.insert(&stage.operation_id)
                && stage.stage_completed_at_ms.is_some()
                && stage.validate_clocks().is_ok()
        })
    }

    #[must_use]
    pub fn completed_all_stages(&self) -> bool {
        self.has_complete_stage_evidence()
            && self
                .reopen_verification
                .as_ref()
                .is_some_and(ReopenVerification::passed)
    }
}

#[must_use]
pub fn compare_stage_prefix(
    reference: &StageCadenceJournal,
    candidate: &StageCadenceJournal,
) -> StagePrefixComparison {
    let prefix_len = reference.stages.len().min(candidate.stages.len());
    let mut matched = 0_u32;
    let mut first_mismatch = None;
    for idx in 0..prefix_len {
        let lhs = &reference.stages[idx];
        let rhs = &candidate.stages[idx];
        if lhs.stage_index == rhs.stage_index && lhs.geometry_digest == rhs.geometry_digest {
            matched += 1;
        } else {
            first_mismatch = Some(lhs.stage_index);
            break;
        }
    }
    if first_mismatch.is_none() && candidate.stages.len() < reference.stages.len() {
        first_mismatch = Some(reference.stages[prefix_len].stage_index);
    }
    StagePrefixComparison {
        compared_stages: prefix_len as u32,
        matched_prefix_stages: matched,
        prefix_matches: first_mismatch.is_none(),
        first_mismatch_stage: first_mismatch,
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum StageCadenceError {
    #[error("stage identifier or digest is empty")]
    InvalidIdentifier,
    #[error("stage or redraw timestamp precedes command acceptance")]
    ClockRegression,
    #[error("operation or stage already recorded (duplicate delivery rejected)")]
    DuplicateDelivery,
    #[error("stage execution interrupted before completion")]
    Interrupted,
    #[error("target lost foreground visibility")]
    ForegroundLost,
    #[error("stage index is outside 1..=expected_total_stages")]
    StageOutOfRange,
    #[error("independent document reopen verification failed")]
    ReopenMismatch,
}

#[cfg(test)]
mod tests;
