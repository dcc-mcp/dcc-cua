use rstest::rstest;
use serde_json::{Value, json};

use crate::snapshot::normalize;

#[rstest]
#[case(json!(true))]
#[case(json!(false))]
#[case(Value::Null)]
fn snapshot_normalization_preserves_nullable_pattern_availability(#[case] available: Value) {
    let raw = json!({"root": {
        "runtime_id": "control",
        "value_pattern_available": available,
        "invoke_pattern_available": available,
        "range_value_pattern_available": available,
        "children": []
    }});
    let (snapshot, _) = normalize(&raw).unwrap();
    for property in [
        "value_pattern_available",
        "invoke_pattern_available",
        "range_value_pattern_available",
    ] {
        assert_eq!(snapshot["elements"][0][property], available);
    }
}

#[rstest]
fn snapshot_normalization_keeps_unknown_pattern_availability_unknown() {
    let (snapshot, _) = normalize(&json!({"root":{"children":[]}})).unwrap();
    for property in [
        "value_pattern_available",
        "invoke_pattern_available",
        "range_value_pattern_available",
    ] {
        assert!(snapshot["elements"][0][property].is_null());
    }
}

#[rstest]
fn windows_uia_snapshot_cache_keeps_sensitive_values_live() {
    let backend = include_str!("../../assets/windows_uia_backend.ps1");
    let cache = backend
        .split("foreach ($property in @(")
        .nth(1)
        .unwrap()
        .split(")) { $SnapshotCacheRequest.Add($property) }")
        .next()
        .unwrap();
    assert!(!cache.contains("ValuePattern]::ValueProperty"));
    assert!(backend.contains("$SnapshotCacheRequest.TreeFilter = $TrueCondition"));
    assert!(backend.contains("$SnapshotCacheRequest.AutomationElementMode = [System.Windows.Automation.AutomationElementMode]::Full"));

    let value_reader = backend
        .split("function Cached-Value-Pattern-Metadata")
        .nth(1)
        .unwrap()
        .split("function Cached-Pattern-Available")
        .next()
        .unwrap();
    let live_password_check = value_reader.find("$element.Current.IsPassword").unwrap();
    let live_value_read = value_reader
        .find("$element.GetCurrentPropertyValue")
        .unwrap();
    assert!(live_password_check < live_value_read);
    assert!(backend.contains("$snapshotCache.Dispose()"));
}

#[rstest]
#[case(true, "ordinary", true)]
#[case(false, "credential", true)]
#[case(false, "ordinary", false)]
fn snapshot_normalization_redacts_credential_values(
    #[case] is_password: bool,
    #[case] category: &str,
    #[case] redacted: bool,
) {
    let (snapshot, _) = normalize(&json!({"root": {
        "is_password": is_password,
        "policy_category": category,
        "value": "synthetic fixture value",
        "value_pattern_available": true,
        "children": []
    }}))
    .unwrap();
    let element = &snapshot["elements"][0];
    assert_eq!(element["value"].is_null(), redacted);
    if !redacted {
        assert_eq!(element["value"], "synthetic fixture value");
    }
    assert_eq!(element["value_pattern_available"], true);
}

#[cfg(windows)]
#[rstest]
fn powershell_value_metadata_redacts_secrets_without_provider_reads() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(root.join("src/tests/uia_value_metadata.ps1"))
        .arg(root.join("assets/windows_uia_backend.ps1"))
        .creation_flags(0x0800_0000)
        .output()
        .expect("run metadata-only PowerShell regression");
    assert!(
        output.status.success(),
        "metadata-only fixture failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
