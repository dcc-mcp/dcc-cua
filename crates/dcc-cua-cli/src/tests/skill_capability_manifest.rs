//! The published manifest must expose a single deterministic degradation
//! vocabulary for stateful skills on a standalone instance.

use rstest::rstest;
use serde_json::json;

#[rstest]
fn manifest_publishes_skill_capability_degradation_contract() {
    let contract = crate::manifest::document()["skill_capability"].clone();
    assert_eq!(contract["scope"], "standalone_instance");
    assert_eq!(contract["in_process_executor"], false);
    assert_eq!(contract["stateful_skills"], json!(["ui-control"]));
    assert_eq!(contract["error_kind_field"], "error.kind");
    assert_eq!(contract["never_report"], json!(["skill-already-loaded"]));
    assert!(
        contract["next_hop_route"]
            .as_str()
            .unwrap()
            .contains("--pixels-only")
    );
}

#[rstest]
fn manifest_degraded_reasons_match_the_core_vocabulary() {
    let reasons = crate::manifest::document()["skill_capability"]["degraded_reasons"]
        .as_array()
        .unwrap()
        .clone();
    let values: Vec<&str> = reasons
        .iter()
        .map(|reason| reason["value"].as_str().unwrap())
        .collect();
    assert!(values.contains(&"in_process_executor_unavailable"));
    assert!(values.contains(&"skill_not_available"));
    for reason in &reasons {
        assert!(!reason["meaning"].as_str().unwrap().is_empty());
        assert!(!reason["next_hop"].as_str().unwrap().is_empty());
    }
}
