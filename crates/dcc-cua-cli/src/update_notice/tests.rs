use super::*;
use crate::update::policy::write_record_in;
use rstest::rstest;

#[rstest]
#[case(Some("true"), None, None, true)]
#[case(Some("1"), None, None, true)]
#[case(None, Some("1"), None, true)]
#[case(None, None, Some("1"), true)]
#[case(Some("false"), Some("0"), Some("0"), false)]
#[case(None, None, None, false)]
fn update_check_env_disable_honors_dcc_mcp_and_cua_flags(
    #[case] ci: Option<&str>,
    #[case] no_update_check: Option<&str>,
    #[case] mcp_disable: Option<&str>,
    #[case] expected: bool,
) {
    assert_eq!(
        is_disabled_in_env_values(
            ci.map(OsStr::new),
            no_update_check.map(OsStr::new),
            mcp_disable.map(OsStr::new),
        ),
        expected
    );
}

#[rstest]
fn off_policy_suppresses_proactive_and_mcp_notices() {
    let home = tempfile::tempdir().unwrap();
    let timestamp = now();
    CachedCheck::from_latest(timestamp, Some("999.0.0".into()))
        .write(home.path())
        .unwrap();
    write_record_in(home.path(), UpdatePolicy::Off, timestamp).unwrap();

    assert!(cached_notice(home.path()).is_none());
    assert!(cached_mcp_notice(home.path()).is_none());
    assert!(cached_notice_metadata(home.path()).is_none());
}

#[rstest]
fn legacy_cached_check_json_yields_structured_metadata_and_policy_aware_notices() {
    let home = tempfile::tempdir().unwrap();
    let timestamp = now();
    // Legacy format with only checked_at + latest
    fs::write(
        home.path().join(CACHE_NAME),
        serde_json::json!({
            "checked_at": timestamp,
            "latest": "1.999.0"
        })
        .to_string(),
    )
    .unwrap();

    let check = CachedCheck::read(home.path()).unwrap();
    let ask_notice = check
        .notice_for("1.28.0", timestamp, UpdatePolicy::Ask)
        .unwrap();
    assert!(ask_notice.contains("policy: ask"));
    assert!(ask_notice.contains(UPDATE_COMMAND));
    assert!(ask_notice.contains(POLICY_COMMAND));

    let auto_same_major = check
        .notice_for("1.28.0", timestamp, UpdatePolicy::Auto)
        .unwrap();
    assert!(auto_same_major.contains("same-major auto-update authorized"));
    assert!(auto_same_major.contains(UPDATE_COMMAND));

    let major_check = CachedCheck::from_latest_for("1.28.0", timestamp, Some("2.0.0".into()));
    let auto_major = major_check
        .notice_for("1.28.0", timestamp, UpdatePolicy::Auto)
        .unwrap();
    assert!(auto_major.contains("policy: ask for major/prerelease upgrade"));

    let meta_ask = check.metadata_for("1.28.0", UpdatePolicy::Ask);
    assert!(meta_ask.update_available);
    assert_eq!(meta_ask.policy, UpdatePolicy::Ask);
    assert!(meta_ask.same_major);
    assert!(!meta_ask.auto_eligible);

    let meta_off = check.metadata_for("1.28.0", UpdatePolicy::Off);
    assert_eq!(meta_off.policy, UpdatePolicy::Off);
    assert!(!meta_off.auto_eligible);

    let meta = check.metadata_for("1.28.0", UpdatePolicy::Auto);
    assert_eq!(meta.current_version, "1.28.0");
    assert_eq!(meta.latest_version.as_deref(), Some("1.999.0"));
    assert!(meta.update_available);
    assert_eq!(meta.policy, UpdatePolicy::Auto);
    assert!(meta.same_major);
    assert!(meta.auto_eligible);
    assert_eq!(meta.update_command, UPDATE_COMMAND);
    assert_eq!(meta.policy_command, POLICY_COMMAND);
    assert!(meta.refreshes_skills);

    let major_meta = major_check.metadata_for("1.28.0", UpdatePolicy::Auto);
    assert!(major_meta.update_available);
    assert!(!major_meta.same_major);
    assert!(!major_meta.auto_eligible);

    let mcp_text = cached_mcp_notice(home.path()).unwrap();
    assert!(mcp_text.contains("update_metadata:"));
    assert!(mcp_text.contains("\"auto_eligible\":false"));
    assert!(mcp_text.contains("\"refreshes_skills\":true"));
    assert!(mcp_text.contains("\"policy\":\"ask\""));
}

#[rstest]
fn cached_check_round_trip_writes_structured_fields() {
    let home = tempfile::tempdir().unwrap();
    let timestamp = 1_700_000_000;
    let built = CachedCheck::from_latest_for("1.28.0", timestamp, Some("1.29.0".into()));
    built.write(home.path()).unwrap();
    let parsed: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.path().join(CACHE_NAME)).unwrap()).unwrap();
    assert_eq!(parsed["current_version"], "1.28.0");
    assert_eq!(parsed["latest_version"], "1.29.0");
    assert_eq!(parsed["update_available"], true);
    assert_eq!(parsed["same_major"], true);
    assert!(parsed.get("auto_eligible").is_none());
    assert_eq!(parsed["update_command"], UPDATE_COMMAND);
    assert_eq!(parsed["policy_command"], POLICY_COMMAND);
    assert_eq!(parsed["refreshes_skills"], true);
}
