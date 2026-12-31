use rstest::rstest;
use windows::Win32::UI::WindowsAndMessaging::{WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE};

use super::*;

#[rstest]
#[case("", 1234, false)]
#[case("   ", 1234, false)]
#[case("0", 0, false)]
#[case("0;invalid,-5", 1234, false)]
#[case("1234", 0, false)]
#[case("1234", 1234, true)]
#[case("1234", 5678, false)]
#[case("111, 222;333\t444\n555", 333, true)]
#[case("111, 222;333\t444\n555", 999, false)]
#[case("0,invalid,42", 42, true)]
fn pid_registration_requires_explicit_nonzero_match(
    #[case] raw: &str,
    #[case] pid: u32,
    #[case] expected: bool,
) {
    assert_eq!(is_pid_registered(pid, raw), expected);
}

#[rstest]
#[case(r"C:\Program Files\ChatGPT\ChatGPT.exe", true)]
#[case(r"C:\Program Files\Codex\codex.exe", true)]
#[case("/opt/Antigravity/ANTIGRAVITY.EXE", true)]
#[case("Codex.exe", true)]
#[case(r"C:\Windows\System32\notepad.exe", false)]
#[case(r"C:\Temp\Codex.exe.bak", false)]
#[case("", false)]
fn image_name_matches_expected_agent_executables_case_insensitively(
    #[case] path: &str,
    #[case] expected: bool,
) {
    let wide: Vec<u16> = path.encode_utf16().collect();
    assert_eq!(is_agent_overlay_image_name(&wide), expected);
}

#[rstest]
#[case(true, WDA_EXCLUDEFROMCAPTURE.0, true)]
#[case(true, WDA_NONE.0, false)]
#[case(true, WDA_MONITOR.0, false)]
#[case(false, WDA_EXCLUDEFROMCAPTURE.0, false)]
#[case(false, WDA_NONE.0, false)]
fn capture_exclusion_requires_successful_exclude_from_capture_affinity(
    #[case] query_ok: bool,
    #[case] affinity: u32,
    #[case] expected: bool,
) {
    assert_eq!(has_capture_exclusion(query_ok, affinity), expected);
}
