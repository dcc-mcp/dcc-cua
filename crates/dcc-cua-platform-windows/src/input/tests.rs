use super::*;
use rstest::rstest;

#[rstest]
fn point_only_overlay_move_preserves_coordinates_without_inventing_target_bounds() {
    let command = upstream_overlay_command(WindowsOverlayCommand::MoveTo {
        x: -20.5,
        y: 42.0,
        heading: 0.75,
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
    assert_eq!(target, None);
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
}

#[rstest]
#[case("win")]
#[case("windows")]
#[case("meta")]
#[case("cmd")]
#[case("command")]
fn windows_modifier_uses_the_extended_scan_code_in_both_directions(#[case] alias: &str) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, VK_LWIN,
    };
    let vk = modifier_virtual_key(alias).unwrap();
    assert_eq!(vk, VK_LWIN);
    for released in [false, true] {
        // SAFETY: keyboard_input initializes the keyboard variant of INPUT.
        let input = unsafe { keyboard_input(vk, released).Anonymous.ki };
        assert_ne!(input.dwFlags & KEYEVENTF_SCANCODE, 0);
        assert_ne!(input.dwFlags & KEYEVENTF_EXTENDEDKEY, 0);
        assert_eq!(input.dwFlags & KEYEVENTF_KEYUP != 0, released);
    }
}

#[rstest]
fn enter_and_keypad_enter_use_distinct_prefixes_on_press_and_release() {
    for up in [false, true] {
        // SAFETY: keyboard_input sets the keyboard variant of INPUT.
        let (main, keypad) = unsafe {
            (
                keyboard_input(virtual_key("Return").unwrap(), up)
                    .Anonymous
                    .ki,
                keyboard_input(virtual_key("NumpadEnter").unwrap(), up)
                    .Anonymous
                    .ki,
            )
        };
        assert_ne!(main.wScan, 0);
        assert_eq!(main.wScan, keypad.wScan);
        assert_eq!(main.dwFlags & KEYEVENTF_EXTENDEDKEY, 0);
        assert_eq!(keypad.dwFlags, main.dwFlags | KEYEVENTF_EXTENDEDKEY);
    }
}
