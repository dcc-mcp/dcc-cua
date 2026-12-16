//! Read-only post-action effect observation across top-level windows and target frames.
//!
//! Preserves the exact-window authorization model: top-level window snapshots
//! are strictly read-only observations and never grant control of any window.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::contracts::{ComputerUseToolResult, ComputerUseToolStatus};

#[cfg(test)]
mod tests;

/// Read-only snapshot of one visible top-level window on the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopLevelWindowSnapshot {
    pub pid: u32,
    pub hwnd: u64,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_name: String,
    pub is_foreground: bool,
}

/// Kind of top-level window change observed across a mutating action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowChangeKind {
    Appeared,
    TitleChanged,
    ForegroundChanged,
    Disappeared,
}

/// One read-only top-level window difference observed between pre-action and
/// post-action snapshots. Never grants control of the referenced window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowChange {
    pub kind: WindowChangeKind,
    pub pid: u32,
    pub hwnd: u64,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_title: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_name: String,
    pub is_foreground: bool,
    pub is_target_window: bool,
}

/// Three-way observed effect status for a mutating action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionEffectStatus {
    TargetChanged,
    EffectElsewhere,
    NoVisibleChange,
}

/// Before-vs-after digest comparison of the exact target window frame.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetFrameDigestComparison {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
}

impl TargetFrameDigestComparison {
    #[must_use]
    pub fn from_digests(before: Option<u64>, after: Option<u64>) -> Self {
        let changed = match (before, after) {
            (Some(b), Some(a)) => Some(b != a),
            _ => None,
        };
        Self {
            before: before.map(format_frame_digest),
            after: after.map(format_frame_digest),
            changed,
        }
    }
}

/// Aggregated read-only effect observation attached to a mutating action result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionEffectReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_status: Option<ActionEffectStatus>,
    pub target_frame_digest: TargetFrameDigestComparison,
    pub window_changes: Vec<WindowChange>,
}

#[must_use]
pub fn format_frame_digest(digest: u64) -> String {
    format!("{digest:016x}")
}

/// Fast 64-bit FNV-1a digest over encoded image bytes when raw BGRA pixels are
/// unavailable (for example SDK or Unix screenshot routes).
#[must_use]
pub fn frame_bytes_digest(bytes: &[u8]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Convert read-only native window inventory rows into top-level snapshots,
/// excluding ghost/IME helper windows while keeping rows whose `app_name`
/// could not be queried (e.g. elevated processes).
#[must_use]
pub fn top_level_window_snapshots_from_inventory(rows: &[Value]) -> Vec<TopLevelWindowSnapshot> {
    rows.iter()
        .filter(|row| !crate::window_target::is_ghost_window_row(row))
        .filter_map(|row| {
            let pid = row["pid"].as_u64().and_then(|v| u32::try_from(v).ok())?;
            let hwnd = row["window_id"].as_u64()?;
            Some(TopLevelWindowSnapshot {
                pid,
                hwnd,
                title: row["title"].as_str().unwrap_or_default().to_owned(),
                app_name: row["app_name"].as_str().unwrap_or_default().to_owned(),
                is_foreground: row["is_foreground"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// Best-effort read-only snapshot of on-screen top-level windows across all
/// processes. Returns `None` when native window inventory is unavailable on
/// the current platform or fails; never fails an action and never grants
/// control over any window.
#[must_use]
pub fn capture_top_level_window_snapshot() -> Option<Vec<TopLevelWindowSnapshot>> {
    #[cfg(windows)]
    {
        crate::window_target::application_effect_inventory().ok()
    }
    #[cfg(not(windows))]
    {
        let rows = crate::window_target::native_inventory(None, true)?.ok()?;
        Some(top_level_window_snapshots_from_inventory(&rows))
    }
}

/// Compute read-only top-level window changes between `before` and `after`.
#[must_use]
pub fn diff_window_snapshots(
    before: &[TopLevelWindowSnapshot],
    after: &[TopLevelWindowSnapshot],
    target_hwnd: u64,
) -> Vec<WindowChange> {
    let before_map: BTreeMap<(u64, u32), &TopLevelWindowSnapshot> = before
        .iter()
        .map(|window| ((window.hwnd, window.pid), window))
        .collect();
    let after_map: BTreeMap<(u64, u32), &TopLevelWindowSnapshot> = after
        .iter()
        .map(|window| ((window.hwnd, window.pid), window))
        .collect();

    let mut changes = Vec::new();

    for (&(hwnd, pid), after_win) in &after_map {
        let is_target_window = hwnd == target_hwnd;
        match before_map.get(&(hwnd, pid)) {
            None => {
                changes.push(WindowChange {
                    kind: WindowChangeKind::Appeared,
                    pid,
                    hwnd,
                    title: after_win.title.clone(),
                    previous_title: None,
                    app_name: after_win.app_name.clone(),
                    is_foreground: after_win.is_foreground,
                    is_target_window,
                });
            }
            Some(before_win) => {
                if before_win.title != after_win.title {
                    changes.push(WindowChange {
                        kind: WindowChangeKind::TitleChanged,
                        pid,
                        hwnd,
                        title: after_win.title.clone(),
                        previous_title: Some(before_win.title.clone()),
                        app_name: after_win.app_name.clone(),
                        is_foreground: after_win.is_foreground,
                        is_target_window,
                    });
                }
                if before_win.is_foreground != after_win.is_foreground {
                    changes.push(WindowChange {
                        kind: WindowChangeKind::ForegroundChanged,
                        pid,
                        hwnd,
                        title: after_win.title.clone(),
                        previous_title: None,
                        app_name: after_win.app_name.clone(),
                        is_foreground: after_win.is_foreground,
                        is_target_window,
                    });
                }
            }
        }
    }

    for (&(hwnd, pid), before_win) in &before_map {
        if !after_map.contains_key(&(hwnd, pid)) {
            changes.push(WindowChange {
                kind: WindowChangeKind::Disappeared,
                pid,
                hwnd,
                title: before_win.title.clone(),
                previous_title: None,
                app_name: before_win.app_name.clone(),
                is_foreground: false,
                is_target_window: hwnd == target_hwnd,
            });
        }
    }

    changes.sort_by_key(|change| (change.kind, change.hwnd, change.pid));
    changes
}

fn has_elsewhere_effect(window_changes: &[WindowChange]) -> bool {
    window_changes.iter().any(|change| {
        !change.is_target_window
            && match change.kind {
                WindowChangeKind::Appeared
                | WindowChangeKind::Disappeared
                | WindowChangeKind::TitleChanged => true,
                // Another window losing foreground because the target was
                // activated is not an external effect; gaining foreground is.
                WindowChangeKind::ForegroundChanged => change.is_foreground,
            }
    })
}

fn has_target_title_change(window_changes: &[WindowChange]) -> bool {
    window_changes
        .iter()
        .any(|change| change.is_target_window && change.kind == WindowChangeKind::TitleChanged)
}

/// Derive the three-way effect status from target-frame digest comparison and
/// top-level window changes. Returns `None` when neither a target-frame
/// comparison nor an observed window effect is available.
#[must_use]
pub fn derive_action_effect_status(
    target_frame_changed: Option<bool>,
    window_changes: &[WindowChange],
) -> Option<ActionEffectStatus> {
    if target_frame_changed == Some(true) {
        return Some(ActionEffectStatus::TargetChanged);
    }
    if has_elsewhere_effect(window_changes) {
        return Some(ActionEffectStatus::EffectElsewhere);
    }
    if has_target_title_change(window_changes) {
        return Some(ActionEffectStatus::TargetChanged);
    }
    if target_frame_changed == Some(false) {
        return Some(ActionEffectStatus::NoVisibleChange);
    }
    None
}

/// Build an [`ActionEffectReport`] from pre/post target frame digests and
/// pre/post read-only top-level window snapshots.
#[must_use]
pub fn build_action_effect_report(
    target_hwnd: u64,
    before_frame_digest: Option<u64>,
    after_frame_digest: Option<u64>,
    before_windows: Option<&[TopLevelWindowSnapshot]>,
    after_windows: Option<&[TopLevelWindowSnapshot]>,
) -> ActionEffectReport {
    let target_frame_digest =
        TargetFrameDigestComparison::from_digests(before_frame_digest, after_frame_digest);
    let window_changes = match (before_windows, after_windows) {
        (Some(before), Some(after)) => diff_window_snapshots(before, after, target_hwnd),
        _ => Vec::new(),
    };
    let effect_status = derive_action_effect_status(target_frame_digest.changed, &window_changes);
    ActionEffectReport {
        effect_status,
        target_frame_digest,
        window_changes,
    }
}

/// Attach the observed effect report to a mutating action's tool result while
/// keeping existing delivery fields (`confirmed`, `input_sent`,
/// `consumer_effect_confirmed`) backward-compatible.
pub fn apply_action_effect_report(result: &mut ComputerUseToolResult, report: &ActionEffectReport) {
    let Some(object) = result.value.as_object_mut() else {
        return;
    };
    object.insert("window_changes".into(), json!(report.window_changes));
    object.insert(
        "target_frame_digest".into(),
        json!(report.target_frame_digest),
    );
    let Some(status) = report.effect_status else {
        return;
    };
    object.insert("effect_status".into(), json!(status));
    if result.status == ComputerUseToolStatus::Succeeded {
        if let Some(cua) = object.get_mut("cua").and_then(Value::as_object_mut) {
            let should_upgrade = matches!(
                cua.get("effect").and_then(Value::as_str),
                None | Some("unverifiable")
            );
            if should_upgrade {
                cua.insert("effect".into(), json!(status));
            }
        } else if object.get("effect").and_then(Value::as_str) == Some("unverifiable") {
            object.insert("effect".into(), json!(status));
        }
        if status == ActionEffectStatus::EffectElsewhere && !result.text.contains("window_changes")
        {
            if !result.text.is_empty() && !result.text.ends_with(' ') {
                result.text.push(' ');
            }
            result
                .text
                .push_str("Observed effect in another window; see window_changes.");
        }
    }
}
