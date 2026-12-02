use super::*;
use rstest::rstest;

#[rstest]
fn cursor_presentation_maps_normalized_object_rect_to_screen_space() {
    let rect = cursor_presentation_screen_rect([100, 200, 1000, 800], 0.1, 0.2, 0.25, 0.5).unwrap();
    assert_eq!(rect, [200.0, 360.0, 250.0, 400.0]);
    let highlight = cursor_presentation_highlight(rect);
    #[cfg(windows)]
    {
        assert_eq!(highlight["kind"], "target_glow");
        assert_eq!(highlight["rect"], json!(rect));
    }
    #[cfg(not(windows))]
    {
        assert_eq!(highlight["kind"], "none");
        assert!(highlight["unsupported_reason"].as_str().is_some());
    }
    assert!(cursor_presentation_screen_rect([0, 0, 100, 100], 0.9, 0.0, 0.2, 0.2).is_err());
    assert!(cursor_presentation_screen_rect([0, 0, 100, 100], 0.0, 0.0, 0.0, 0.2).is_err());
    assert!(validate_cursor_presentation_label(Some("Mika · 物体 > 平滑")).is_ok());
    assert!(validate_cursor_presentation_label(Some(" padded ")).is_err());
    assert!(validate_cursor_presentation_label(Some("line\nbreak")).is_err());
    assert!(validate_cursor_presentation_label(Some("spoof\u{202e}label")).is_err());
}

#[rstest]
fn cursor_state_exposes_the_last_presentation_for_the_owning_agent() {
    let presentation = json!({
        "sequence": 2,
        "cursor": {"x": 120.0, "y": 240.0},
        "label": "Mika · 物体 > 平滑"
    });
    let mut state = json!({"session": "session-2", "position": null});
    attach_cursor_presentation_state(&mut state, "Mika", "session-2", Some(&presentation));
    assert_eq!(state["agent_name"], "Mika");
    assert_eq!(state["session_id"], "session-2");
    assert_eq!(state["presentation"], presentation);

    let mut empty = json!({});
    attach_cursor_presentation_state(&mut empty, "Lin", "session-3", None);
    assert_eq!(empty["presentation"], Value::Null);
}

#[rstest]
fn disabled_agent_cursor_cannot_claim_a_successful_presentation() {
    let error = ensure_cursor_presentation_enabled(false).unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::BackendUnavailable);
    assert!(ensure_cursor_presentation_enabled(true).is_ok());
}
