use rstest::rstest;

use super::{
    is_trusted_buddy_overlay_pid, is_trusted_buddy_process_name,
    set_connection_trusted_buddy_overlay_pid, trusted_buddy_overlay_pid_for_connection,
    with_trusted_buddy_overlay_pid,
};

#[rstest]
fn trusted_buddy_process_names_require_exact_executable_match() {
    assert!(is_trusted_buddy_process_name(
        r"C:\Users\demo\.dcc-mcp\bin\dcc-buddy-daemon.exe"
    ));
    assert!(is_trusted_buddy_process_name(
        r"C:\Program Files\DCC Buddy\DCC-BUDDY.EXE"
    ));
    assert!(is_trusted_buddy_process_name("dcc-mcp-desktop.exe"));
    assert!(!is_trusted_buddy_process_name(
        r"C:\Windows\System32\notepad.exe"
    ));
    assert!(!is_trusted_buddy_process_name("dcc-buddy-daemon-spoof.exe"));
}

#[rstest]
fn trusted_buddy_overlay_pid_is_scoped_per_connection_and_request() {
    set_connection_trusted_buddy_overlay_pid("conn-a", Some(4242));
    set_connection_trusted_buddy_overlay_pid("conn-b", Some(4242));
    assert_eq!(
        trusted_buddy_overlay_pid_for_connection("conn-a"),
        Some(4242)
    );
    assert_eq!(
        trusted_buddy_overlay_pid_for_connection("conn-b"),
        Some(4242)
    );

    // Without an active request scope, no overlay PID is exempted.
    assert!(!is_trusted_buddy_overlay_pid(4242));

    // Disconnecting conn-b must not clear conn-a's verified binding.
    set_connection_trusted_buddy_overlay_pid("conn-b", None);
    assert_eq!(trusted_buddy_overlay_pid_for_connection("conn-b"), None);
    assert_eq!(
        trusted_buddy_overlay_pid_for_connection("conn-a"),
        Some(4242)
    );

    // Inside conn-a's request scope, PID 4242 is trusted; inside conn-b's
    // unverified/disconnected scope, the same PID 4242 is NOT trusted.
    with_trusted_buddy_overlay_pid(trusted_buddy_overlay_pid_for_connection("conn-a"), || {
        assert!(is_trusted_buddy_overlay_pid(4242));
    });
    with_trusted_buddy_overlay_pid(trusted_buddy_overlay_pid_for_connection("conn-b"), || {
        assert!(!is_trusted_buddy_overlay_pid(4242));
    });

    // Zero PID is rejected.
    set_connection_trusted_buddy_overlay_pid("conn-a", Some(0));
    assert_eq!(trusted_buddy_overlay_pid_for_connection("conn-a"), None);
}
