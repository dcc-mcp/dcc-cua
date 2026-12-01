use super::*;
use rstest::rstest;

#[rstest]
fn overlay_move_preserves_coordinates_and_optional_target_bounds() {
    let command = upstream_overlay_command(WindowsOverlayCommand::MoveTo {
        x: -20.5,
        y: 42.0,
        heading: 0.75,
        target: Some([10.0, 20.0, 30.0, 40.0]),
    });
    let cursor_overlay::OverlayCommand::MoveTo {
        x,
        y,
        end_heading_radians,
        target,
    } = command
    else {
        panic!("point-only movement must remain a MoveTo command");
    };
    assert_eq!((x, y, end_heading_radians), (-20.5, 42.0, 0.75));
    assert_eq!(target, Some([10.0, 20.0, 30.0, 40.0]));

    let cursor_overlay::OverlayCommand::SnapTo {
        x,
        y,
        heading_radians,
    } = upstream_overlay_command(WindowsOverlayCommand::SnapTo {
        x: 18.0,
        y: 29.0,
        heading: 0.25,
    })
    else {
        panic!("immediate feedback must remain a SnapTo command");
    };
    assert_eq!((x, y, heading_radians), (18.0, 29.0, Some(0.25)));
}

#[rstest]
fn nonmovement_overlay_commands_keep_their_payloads() {
    assert!(matches!(
        upstream_overlay_command(WindowsOverlayCommand::PinAbove(123)),
        cursor_overlay::OverlayCommand::PinAbove(123)
    ));
    let command = upstream_overlay_command(WindowsOverlayCommand::ClickPulse { x: -4.0, y: 8.0 });
    let cursor_overlay::OverlayCommand::ClickPulse { x, y } = command else {
        panic!("click pulse must remain a ClickPulse command");
    };
    assert_eq!((x, y), (-4.0, 8.0));
    let keys = vec!["CTRL".to_owned(), "S".to_owned()];
    let cursor_overlay::OverlayCommand::ShowKeyCombo(pressed) =
        upstream_overlay_command(WindowsOverlayCommand::ShowKeyCombo(keys.clone()))
    else {
        panic!("key feedback must remain a ShowKeyCombo command");
    };
    assert_eq!(pressed, keys);
    assert!(matches!(
        upstream_overlay_command(WindowsOverlayCommand::BeginKeyAction),
        cursor_overlay::OverlayCommand::BeginAction {
            action: cursor_overlay::CursorAction::Key,
            delivery: None,
            target: None
        }
    ));
    assert!(matches!(
        upstream_overlay_command(WindowsOverlayCommand::EndKeyAction),
        cursor_overlay::OverlayCommand::EndAction(cursor_overlay::CursorAction::Key)
    ));
    for label in ["Mika · 物体 > 平滑", "Lin · 挤出"] {
        let cursor_overlay::OverlayCommand::SetSessionLabel(actual) =
            upstream_overlay_command(WindowsOverlayCommand::SetSessionLabel(label.into()))
        else {
            panic!("session label must remain a SetSessionLabel command");
        };
        assert_eq!(actual, label);
    }
}
