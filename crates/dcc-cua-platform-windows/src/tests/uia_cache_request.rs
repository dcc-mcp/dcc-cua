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
