use super::*;
use rstest::rstest;

#[rstest]
fn task_cursor_tool_exposes_only_read_only_cursor_state() {
    assert!(method_allowed(TaskSurface::Window, "cursor_tool"));
    assert!(
        validate_task_method_params(
            "cursor_tool",
            &json!({"tool": "get_agent_cursor_state", "arguments": {}})
        )
        .is_ok()
    );
    assert!(
        validate_task_method_params(
            "cursor_tool",
            &json!({
                "tool": "move_agent_cursor_presentation",
                "arguments": {
                    "x": 0.2,
                    "y": 0.3,
                    "width": 0.25,
                    "height": 0.4,
                    "label": "Mika · 物体 > 平滑"
                }
            })
        )
        .is_ok()
    );
    for invalid in [
        json!({"tool": "set_agent_cursor_enabled", "arguments": {"enabled": true}}),
        json!({"tool": "get_agent_cursor_state", "arguments": {"session": "other"}}),
        json!({"tool": "get_agent_cursor_state"}),
        json!({
            "tool": "move_agent_cursor_presentation",
            "arguments": {"x": 1.0, "y": 0.0, "width": 0.2, "height": 0.2}
        }),
        json!({
            "tool": "move_agent_cursor_presentation",
            "arguments": {"x": 0.0, "y": 0.0, "width": 0.2, "height": 0.2, "session": "other"}
        }),
        json!({
            "tool": "move_agent_cursor_presentation",
            "arguments": {
                "x": 0.0,
                "y": 0.0,
                "width": 0.2,
                "height": 0.2,
                "label": "spoof\u{202e}label"
            }
        }),
    ] {
        assert!(validate_task_method_params("cursor_tool", &invalid).is_err());
    }
}
