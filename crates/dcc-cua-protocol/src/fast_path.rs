//! Deterministic zero-model local fast-path resolver for unambiguous
//! navigation, viewport, and DCC inspection commands.
//!
//! Inspired by Freefall (`instant.py`) and Opensky (`commands.js`): before
//! paying 1–3 seconds for screenshot encoding + VLM round-trip, resolve
//! strictly deterministic single-intent commands locally into typed action
//! sequences (0 screenshots, 0 LLM calls). Any multi-clause, ambiguous, or
//! destructive instruction returns `None` and routes through the full model
//! planner and safety gate.

use serde::{Deserialize, Serialize};

/// Target application class used to guard app-specific shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FastPathAppContext {
    Generic,
    Browser,
    Blender,
    Maya,
    Houdini,
    Max3ds,
    ZBrush,
}

/// Deterministic action emitted by [`resolve_fast_path`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FastPathAction {
    /// Scroll wheel delta in standard detents (`dy > 0` scrolls down, `dy < 0` up).
    Scroll { dx: i32, dy: i32 },
    /// Ordered guarded key sequence (never contains forbidden host chords).
    KeySequence { keys: Vec<String>, delay_ms: u64 },
}

/// Result of resolving a deterministic local command without any VLM call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPathPlan {
    pub command_id: &'static str,
    pub actions: Vec<FastPathAction>,
    pub requires_screenshot: bool,
}

const MULTI_STEP_TOKENS: &[&str] = &[
    " and ", " then ", " after ", " into ", " onto ", " from ", " where ", " delete ", " remove ",
    " send ", " submit ", " pay ", " buy ", " purchase ", "然后", "并且", "之后", "删除", "发送",
    "支付", "购买",
];

/// Resolve an unambiguous local intent into a zero-model [`FastPathPlan`].
///
/// Returns `None` for any multi-step, ambiguous, or risky phrase so it always
/// goes through the full visual planner and confirmation flow.
#[must_use]
pub fn resolve_fast_path(utterance: &str, app: FastPathAppContext) -> Option<FastPathPlan> {
    let trimmed = utterance.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return None;
    }
    let normalized = trimmed
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let padded = format!(" {normalized} ");
    if MULTI_STEP_TOKENS.iter().any(|tok| padded.contains(tok)) {
        return None;
    }

    let key_plan = |command_id: &'static str, keys: &[&str]| {
        Some(FastPathPlan {
            command_id,
            actions: vec![FastPathAction::KeySequence {
                keys: keys.iter().map(|k| (*k).to_owned()).collect(),
                delay_ms: 0,
            }],
            requires_screenshot: false,
        })
    };

    match normalized.as_str() {
        // Universal scroll fast-paths (zero screenshot, zero LLM)
        "scroll down" | "向下滚动" | "往下滚" => Some(FastPathPlan {
            command_id: "scroll_down",
            actions: vec![FastPathAction::Scroll { dx: 0, dy: 3 }],
            requires_screenshot: false,
        }),
        "scroll up" | "向上滚动" | "往上滚" => Some(FastPathPlan {
            command_id: "scroll_up",
            actions: vec![FastPathAction::Scroll { dx: 0, dy: -3 }],
            requires_screenshot: false,
        }),
        "page down" | "下一页" | "向下翻页" => key_plan("page_down", &["PAGEDOWN"]),
        "page up" | "上一页" | "向上翻页" => key_plan("page_up", &["PAGEUP"]),
        // Universal undo / redo / zoom
        "undo" | "撤销" => key_plan("undo", &["CTRL+Z"]),
        "redo" | "重做" => key_plan("redo", &["CTRL+SHIFT+Z"]),
        "zoom in" | "放大" => key_plan("zoom_in", &["CTRL+="]),
        "zoom out" | "缩小" => key_plan("zoom_out", &["CTRL+-"]),
        // Browser-guarded shortcuts (never misfired in DCC apps!)
        "find" | "open find bar" | "查找" if app == FastPathAppContext::Browser => {
            key_plan("browser_find", &["CTRL+F"])
        }
        "reload" | "refresh" | "刷新" if app == FastPathAppContext::Browser => {
            key_plan("browser_reload", &["CTRL+R"])
        }
        "new tab" | "新建标签页" if app == FastPathAppContext::Browser => {
            key_plan("browser_new_tab", &["CTRL+T"])
        }
        "next tab" | "下一个标签页" if app == FastPathAppContext::Browser => {
            key_plan("browser_next_tab", &["CTRL+TAB"])
        }
        // Blender-guarded zero-model viewport & topology inspection shortcuts
        "frame all" | "聚焦全部" if app == FastPathAppContext::Blender => {
            key_plan("blender_frame_all", &["HOME"])
        }
        "frame selected" | "聚焦选中" if app == FastPathAppContext::Blender => {
            key_plan("blender_frame_selected", &["NUMPAD."])
        }
        "wireframe" | "线框模式" | "切换线框" if app == FastPathAppContext::Blender => {
            key_plan("blender_wireframe", &["Z", "4"])
        }
        "solid view" | "实体模式" if app == FastPathAppContext::Blender => {
            key_plan("blender_solid", &["Z", "6"])
        }
        "material preview" | "材质预览" if app == FastPathAppContext::Blender => {
            key_plan("blender_material_preview", &["Z", "2"])
        }
        "toggle edit mode" | "编辑模式" if app == FastPathAppContext::Blender => {
            key_plan("blender_toggle_edit", &["TAB"])
        }
        "orbit right" | "向右旋转视角" if app == FastPathAppContext::Blender => {
            key_plan("blender_orbit_right", &["NUMPAD6", "NUMPAD6", "NUMPAD6"])
        }
        "orbit left" | "向左旋转视角" if app == FastPathAppContext::Blender => {
            key_plan("blender_orbit_left", &["NUMPAD4", "NUMPAD4", "NUMPAD4"])
        }
        "front view" | "正视图" if app == FastPathAppContext::Blender => {
            key_plan("blender_front_view", &["NUMPAD1"])
        }
        "top view" | "顶视图" if app == FastPathAppContext::Blender => {
            key_plan("blender_top_view", &["NUMPAD7"])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_universal_and_blender_fast_paths_without_screenshots() {
        let scroll = resolve_fast_path("Scroll down", FastPathAppContext::Generic).unwrap();
        assert_eq!(scroll.command_id, "scroll_down");
        assert!(!scroll.requires_screenshot);
        assert_eq!(scroll.actions, vec![FastPathAction::Scroll { dx: 0, dy: 3 }]);

        let wire = resolve_fast_path("线框模式", FastPathAppContext::Blender).unwrap();
        assert_eq!(wire.command_id, "blender_wireframe");
        assert_eq!(
            wire.actions,
            vec![FastPathAction::KeySequence {
                keys: vec!["Z".into(), "4".into()],
                delay_ms: 0
            }]
        );
    }

    #[test]
    fn browser_shortcuts_do_not_fire_inside_dcc_apps() {
        assert!(resolve_fast_path("reload", FastPathAppContext::Browser).is_some());
        assert!(resolve_fast_path("reload", FastPathAppContext::Blender).is_none());
        assert!(resolve_fast_path("wireframe", FastPathAppContext::Browser).is_none());
    }

    #[test]
    fn refuses_multi_step_and_destructive_requests() {
        assert!(resolve_fast_path("scroll down and click submit", FastPathAppContext::Browser).is_none());
        assert!(resolve_fast_path("delete the selected mesh", FastPathAppContext::Blender).is_none());
        assert!(resolve_fast_path("撤销然后删除物体", FastPathAppContext::Blender).is_none());
    }
}
