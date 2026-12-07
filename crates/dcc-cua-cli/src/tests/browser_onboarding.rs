use rstest::rstest;

use crate::browser_extension::onboarding::{provider_plan, setup_guidance};

#[rstest]
#[case(true, true, "cdp")]
#[case(true, false, "cdp")]
#[case(false, true, "extension")]
#[case(false, false, "extension")]
fn browser_provider_selection_keeps_cdp_independent_of_extension_setup(
    #[case] cdp: bool,
    #[case] registered: bool,
    #[case] provider: &str,
) {
    let plan = provider_plan(cdp, registered);
    assert_eq!(plan["provider"], provider);
    assert!(plan.get("human_action_required").is_none());
}

#[rstest]
fn browser_onboarding_does_not_confuse_registration_with_installation_or_pairing() {
    let guidance = setup_guidance("chrome", "abcdefghijklmnop");
    assert_eq!(guidance["read_only"], true);
    assert_eq!(guidance["extension_installation"], "unknown");
    assert_eq!(guidance["tab_pairing"], "unknown");
    assert_eq!(guidance["authorization"]["reuse_existing"], true);
    assert_eq!(guidance["steps"][0]["stage"], "task");
    let native = guidance["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["stage"] == "native_host")
        .unwrap();
    assert_eq!(native["command"][4], "chrome");
    assert_eq!(native["command"][6], "abcdefghijklmnop");
    assert_eq!(guidance["completion_requires"].as_array().unwrap().len(), 5);
}
