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

#[rstest]
fn occlusion_regions_excluding_preserves_higher_included_popups() {
    use super::occlusion_regions_excluding;

    let target = 100_u64;
    let popup = 201_u64;
    let foreign = 301_u64;
    let target_bounds = [0, 0, 100, 100];

    // Z-order: popup P -> foreign F -> target T (P completely covers F).
    // F sits below P, so P must NOT be blackened by F.
    let covered_roots = [
        (popup, [10, 10, 50, 50], true),
        (foreign, [10, 10, 50, 50], true),
        (target, target_bounds, true),
    ];
    let regions = occlusion_regions_excluding(
        target,
        target_bounds,
        target_bounds,
        &covered_roots,
        &[popup],
    )
    .unwrap();
    assert!(regions.is_empty());

    // Z-order: popup P -> wider foreign F -> target T.
    // Only the non-popup right half of F is redacted.
    let partial_roots = [
        (popup, [10, 10, 30, 50], true),
        (foreign, [10, 10, 60, 50], true),
        (target, target_bounds, true),
    ];
    let regions = occlusion_regions_excluding(
        target,
        target_bounds,
        target_bounds,
        &partial_roots,
        &[popup],
    )
    .unwrap();
    assert_eq!(regions, vec![[40, 10, 30, 50]]);

    // Z-order: foreign F -> popup P -> target T.
    // Foreign sits ABOVE P, so F still redacts P.
    let above_roots = [
        (foreign, [10, 10, 50, 50], true),
        (popup, [10, 10, 50, 50], true),
        (target, target_bounds, true),
    ];
    let regions =
        occlusion_regions_excluding(target, target_bounds, target_bounds, &above_roots, &[popup])
            .unwrap();
    assert_eq!(regions, vec![[10, 10, 50, 50]]);
}
