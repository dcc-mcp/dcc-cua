use super::*;
use rstest::rstest;

#[rstest]
#[case::verified(42, Some(42), 100, 110, true, true, true)]
#[case::foreign_parent(42, Some(7), 100, 110, true, true, false)]
#[case::no_parent(42, None, 100, 110, true, true, false)]
#[case::missing_host(0, Some(0), 100, 110, true, true, false)]
#[case::missing_birth(42, Some(42), 0, 110, true, true, false)]
#[case::same_birth(42, Some(42), 100, 100, true, true, false)]
#[case::older(42, Some(42), 100, 90, true, true, false)]
#[case::different_logon(42, Some(42), 100, 110, false, true, false)]
#[case::other_executable(42, Some(42), 100, 110, true, false, false)]
fn browser_process_must_be_a_live_direct_descendant(
    #[case] host: u32,
    #[case] parent: Option<u32>,
    #[case] host_birth: u64,
    #[case] child_birth: u64,
    #[case] same_logon: bool,
    #[case] browser: bool,
    #[case] expected: bool,
) {
    assert_eq!(
        belongs_to_host(host, parent, host_birth, child_birth, same_logon, browser),
        expected
    );
}

#[rstest]
fn current_process_is_not_an_embedded_browser() {
    let current = process(std::process::id()).unwrap();
    assert!(logon(current.as_raw_handle()).is_some());
    assert!(!browser_image(current.as_raw_handle()));
}
