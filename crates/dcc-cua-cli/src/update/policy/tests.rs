use super::*;
use rstest::rstest;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[rstest]
fn missing_policy_file_defaults_to_ask() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Ask);

    let shown = run_in(home.path(), &[], 1_700_000_000).unwrap();
    assert_eq!(shown["schema"], POLICY_SCHEMA);
    assert_eq!(shown["schema_version"], 1);
    assert_eq!(shown["policy"], "ask");
    assert_eq!(shown["persisted"], false);
    assert!(shown["updated_at"].is_null());
}

#[rstest]
fn setting_auto_requires_explicit_yes_and_leaves_disk_untouched() {
    let home = tempfile::tempdir().unwrap();
    let error = run_in(home.path(), &strings(&["set", "auto"]), 1_700_000_001).unwrap_err();
    assert!(error.to_string().contains("--yes"), "{error}");
    assert!(!policy_path(home.path()).exists());
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Ask);

    let eq_error = run_in(
        home.path(),
        &strings(&["set", "auto", "--yes=false"]),
        1_700_000_002,
    )
    .unwrap_err();
    assert!(
        eq_error.to_string().contains("unsupported flag"),
        "{eq_error}"
    );
    assert!(!policy_path(home.path()).exists());
}

#[rstest]
fn policy_persistence_round_trips_all_states_with_schema_v1() {
    let home = tempfile::tempdir().unwrap();

    let auto = run_in(
        home.path(),
        &strings(&["set", "auto", "--yes"]),
        1_700_000_010,
    )
    .unwrap();
    assert_eq!(auto["ok"], true);
    assert_eq!(auto["policy"], "auto");
    assert_eq!(auto["updated_at"], 1_700_000_010);

    let raw: Value =
        serde_json::from_str(&fs::read_to_string(policy_path(home.path())).unwrap()).unwrap();
    assert_eq!(
        raw,
        json!({
            "schema_version": 1,
            "policy": "auto",
            "updated_at": 1_700_000_010,
        })
    );
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Auto);

    let off = run_in(home.path(), &strings(&["set", "off"]), 1_700_000_020).unwrap();
    assert_eq!(off["policy"], "off");
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Off);

    let ask = run_in(home.path(), &strings(&["set", "ask"]), 1_700_000_030).unwrap();
    assert_eq!(ask["policy"], "ask");
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Ask);

    let shown = run_in(home.path(), &strings(&["show"]), 1_700_000_040).unwrap();
    assert_eq!(shown["policy"], "ask");
    assert_eq!(shown["persisted"], true);
    assert_eq!(shown["updated_at"], 1_700_000_030);
}

#[rstest]
fn corrupt_or_unsupported_policy_file_fails_safe_to_ask() {
    let home = tempfile::tempdir().unwrap();
    fs::write(policy_path(home.path()), b"{not json").unwrap();
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Ask);
    assert!(read_record_in(home.path()).is_err());

    fs::write(
        policy_path(home.path()),
        r#"{"schema_version":99,"policy":"auto","updated_at":1}"#,
    )
    .unwrap();
    assert_eq!(effective_policy_in(home.path()), UpdatePolicy::Ask);
    assert!(read_record_in(home.path()).is_err());
}

#[rstest]
#[case("1.28.0", "1.28.1", true)]
#[case("1.28.0", "1.29.0", true)]
#[case("0.1.0", "0.2.0", true)]
#[case("1.28.0", "2.0.0", false)]
#[case("0.1.0", "1.0.0", false)]
#[case("1.28.0", "1.29.0-rc.1", false)]
#[case("1.28.0", "1.28.1-alpha.1", false)]
#[case("1.28.0", "1.28.0", false)]
#[case("1.28.0", "1.27.9", false)]
fn same_major_guard_rejects_major_upgrades_prereleases_and_non_upgrades(
    #[case] current: &str,
    #[case] latest: &str,
    #[case] expected_auto: bool,
) {
    let current_v = parse_version(current).unwrap();
    let latest_v = parse_version(latest).unwrap();
    assert_eq!(is_auto_eligible(&current_v, &latest_v), expected_auto);

    let (_, _, auto_for_auto) = version_status(UpdatePolicy::Auto, current, latest).unwrap();
    let (_, _, auto_for_ask) = version_status(UpdatePolicy::Ask, current, latest).unwrap();
    let (_, _, auto_for_off) = version_status(UpdatePolicy::Off, current, latest).unwrap();
    assert_eq!(auto_for_auto, expected_auto);
    assert!(!auto_for_ask);
    assert!(!auto_for_off);
}
