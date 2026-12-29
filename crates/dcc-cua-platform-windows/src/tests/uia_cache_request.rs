use rstest::rstest;
use serde_json::{Value, json};

use crate::snapshot::{normalize, resolve_index_with_history};

#[rstest]
#[case(true)]
#[case(false)]
fn normalization_preserves_traversal_evidence(#[case] truncated: bool) {
    let raw = json!({"root":{"children":[]}, "truncated":truncated});
    let (snapshot, _) = normalize(&raw).unwrap();
    assert_eq!(snapshot["truncated"], truncated);
}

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

#[rstest]
fn snapshot_normalization_carries_document_metadata_and_selection() {
    let raw = json!({
        "root": {
            "runtime_id": "document",
            "control_type": "ControlType.Document",
            "selected": true,
            "children": []
        },
        "document_title": "Example",
        "document_url": "https://example.test/",
        "focused_element": {"name": "Email", "role": "Edit"},
        "selected_elements": ["Option A"],
    });
    let (snapshot, _) = normalize(&raw).unwrap();
    assert_eq!(snapshot["document_title"], "Example");
    assert_eq!(snapshot["document_url"], "https://example.test/");
    assert_eq!(snapshot["focused_element"]["name"], "Email");
    assert_eq!(snapshot["selected_elements"][0], "Option A");
    assert_eq!(snapshot["elements"][0]["selected"], true);
}

#[rstest]
fn powershell_backend_supports_document_scope_and_summary_metadata() {
    let backend = include_str!("../../assets/windows_uia_backend.ps1");
    let native = include_str!("../../assets/windows_uia_native.cs");
    assert!(backend.contains("function Snapshot-Scope-Roots"));
    assert!(backend.contains("function Document-Metadata"));
    assert!(backend.contains("function Find-Documents"));
    assert!(backend.contains("function Active-Document"));
    assert!(backend.contains("Get-UiaPathOwner $current $root"));
    assert!(backend.contains("$script:scopeFocus = Get-ScopedFocus $root"));
    assert!(backend.contains("$cached.HasKeyboardFocus"));
    assert!(backend.contains("snapshot_scope"));
    assert!(backend.contains("document_title"));
    assert!(backend.contains("document_url"));
    assert!(backend.contains("focused_element"));
    assert!(backend.contains("selected_elements"));
    assert!(backend.contains("Is-Document-Element"));
    // One active document is resolved per request and shared by the header and
    // the element tree, so focus/selection changes cannot mix two documents.
    assert!(backend.contains("$script:activeDocument = Active-Document $root $documents"));
    assert!(backend.contains("Document-Metadata $root $activeDocument"));
    assert!(backend.contains("Snapshot-Scope-Roots $root $activeDocument"));
    // Action lookup starts from the window root (Find-By-Id), so its bounded
    // depth must exceed the snapshot's document-relative budget to keep deep
    // document controls reachable. Both remain bounded and fence-checked.
    let windows_source = include_str!("../../src/windows.rs");
    assert!(windows_source.contains("\"max_depth\": 256"));
    assert!(backend.contains("if ($depth -ge $payload.max_depth) { return $null }"));
    assert!(backend.contains("Get-Raw-Tree-Depth"));
    assert!(backend.contains("Test-Raw-Tree-Serialization-Risk"));
    assert!(backend.contains("$enumeration.Truncated"));
    assert!(native.contains("class RelatedPopupEnumeration"));
    assert!(native.contains("truncated = true"));
}

#[rstest]
fn normalized_elements_carry_stable_backend_identity() {
    let raw = json!({"root": {
        "runtime_id": "root", "control_type": "ControlType.Window",
        "children": [
            {
                "runtime_id": "stable-email", "control_type": "ControlType.Edit",
                "name": "Email", "children": []
            },
            {
                "fallback_path": "0.1", "control_type": "ControlType.Button",
                "name": "Go", "children": []
            }
        ]
    }});
    let (snapshot, _) = normalize(&raw).unwrap();
    let elements = snapshot["elements"].as_array().unwrap();
    assert_eq!(elements[1]["element_identity"], "stable-email");
    // A positional fallback has no stable identity, so it must not be used to
    // authorize a token rebind after a new snapshot.
    assert_eq!(elements[2]["element_identity"], "");
}

#[rstest]
fn positional_token_cannot_rebind_even_when_replaced_at_the_same_path() {
    // First snapshot: a positional control at fallback path 0.0.
    let before_raw = json!({"root": {
        "runtime_id": "root", "control_type": "ControlType.Window",
        "children": [{
            "fallback_path": "0.0", "control_type": "ControlType.Edit",
            "name": "Old", "children": []
        }]
    }});
    let (before, previous) = normalize(&before_raw).unwrap();
    let old_token = before["elements"][1]["element_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Second snapshot: a DIFFERENT control now occupies the same position.
    let after_raw = json!({"root": {
        "runtime_id": "root", "control_type": "ControlType.Window",
        "children": [{
            "fallback_path": "0.0", "control_type": "ControlType.Edit",
            "name": "New", "children": []
        }]
    }});
    let (_, current) = normalize(&after_raw).unwrap();
    assert!(
        resolve_index_with_history(
            &current,
            std::slice::from_ref(&previous),
            None,
            Some(&old_token),
        )
        .is_err(),
        "a positional control id must never rebind a stale token"
    );
}

#[cfg(windows)]
#[rstest]
fn synthetic_worker_and_rust_agree_on_host_documents_chrome_and_native_menus() {
    use crate::{UiaSnapshotScope, UiaTarget, snapshot::normalize_scoped};
    use std::os::windows::process::CommandExt;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(root.join("src/tests/uia_scope_snapshot.ps1"))
        .arg(root.join("assets/windows_uia_backend.ps1"))
        .arg("-EmitSnapshots")
        .creation_flags(0x0800_0000)
        .output()
        .expect("run synthetic ownership fixture");
    assert!(output.status.success(), "scope fixture failed");
    let snapshots: Value = serde_json::from_slice(&output.stdout).expect("synthetic worker output");
    let target = UiaTarget {
        process_id: 100,
        window_handle: 10,
    };
    for (name, mode, count) in [
        ("all", UiaSnapshotScope::All, 4),
        ("document", UiaSnapshotScope::Document, 2),
        ("chrome", UiaSnapshotScope::Chrome, 2),
        ("menu", UiaSnapshotScope::All, 1),
    ] {
        let (view, state) = normalize_scoped(&snapshots[name], target, mode, 123, 8).unwrap();
        assert_eq!(view["node_count"], count, "{name}");
        if matches!(name, "all" | "document") {
            assert_eq!(view["document_url_sha256"].as_str().unwrap().len(), 64);
            let mut changed = snapshots[name].clone();
            changed["document_url_sha256"] = json!("0".repeat(64));
            assert!(normalize_scoped(&changed, target, mode, 123, 8).is_err());
        }
        assert_eq!(state.owners.len(), count as usize);
        assert!(!view.to_string().contains("CANARY"));
        assert!(view.get("scope_anchors").is_none());
    }
}

#[cfg(windows)]
#[rstest]
#[case::value_metadata("uia_value_metadata.ps1")]
#[case::popup_discovery("uia_popup_discovery.ps1")]
#[case::scope_snapshot("uia_scope_snapshot.ps1")]
#[case::scope_native("uia_scope_native.ps1")]
fn powershell_snapshot_evidence_without_provider_reads(#[case] script: &str) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(root.join("src/tests").join(script))
        .arg(root.join("assets/windows_uia_backend.ps1"))
        .creation_flags(0x0800_0000)
        .output()
        .expect("run isolated PowerShell regression");
    assert!(
        output.status.success(),
        "snapshot fixture {script} failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[rstest]
#[case("ControlType.Pane", "Edit", "Edit")]
#[case("ControlType.Pane", "Button", "Button")]
#[case("ControlType.Pane", "ComboBox", "ComboBox")]
#[case("ControlType.Pane", "ComboBoxEx32", "ComboBox")]
#[case("ControlType.Pane", "DirectUIHWND", "Pane")]
#[case("ControlType.TabItem", "Tab", "TabItem")]
fn snapshot_normalization_maps_win32_pane_control_classes_to_semantic_roles(
    #[case] control_type: &str,
    #[case] class_name: &str,
    #[case] expected_role: &str,
) {
    let (snapshot, _) = crate::snapshot::normalize(&json!({"root": {
        "runtime_id": "42.99",
        "fallback_path": "0",
        "name": "dialog control",
        "automation_id": "1148",
        "class_name": class_name,
        "control_type": control_type,
        "is_password": false,
        "policy_tier": "task_grant",
        "policy_category": "ordinary",
        "value": "C:\\temp\\ext.zip",
        "value_pattern_available": false,
        "children": []
    }}))
    .unwrap();
    assert_eq!(snapshot["elements"][0]["role"], expected_role);
    assert_eq!(snapshot["elements"][0]["value"], "C:\\temp\\ext.zip");
}

#[rstest]
fn windows_uia_click_handler_supports_selection_item_pattern() {
    let backend = include_str!("../../assets/windows_uia_backend.ps1");
    let click_start = backend
        .find("if ($action -eq \"click\")")
        .expect("click handler present");
    let click_section = &backend[click_start..];
    assert!(click_section.contains("[System.Windows.Automation.SelectionItemPattern]::Pattern"));
    assert!(click_section.contains("$pattern.Select()"));
}

#[rstest]
fn token_from_incremental_snapshot_rebinds_to_unchanged_element() {
    // Two observations of the same window. The element keeps its stable UIA
    // identity (runtime_id) but the backend mints a new snapshot id/token.
    let raw = json!({"root": {
        "runtime_id": "root", "control_type": "ControlType.Window",
        "children": [{
            "runtime_id": "email-field", "control_type": "ControlType.Edit",
            "name": "Email", "value": "", "children": []
        }]
    }});
    let (before, previous) = normalize(&raw).unwrap();
    let old_token = before["elements"][1]["element_token"]
        .as_str()
        .unwrap()
        .to_owned();

    let (after, current) = normalize(&raw).unwrap();
    let new_token = after["elements"][1]["element_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(old_token, new_token);

    // The prior token still resolves to the same logical element, but the
    // returned index addresses the *current* fence (so expected_fence is fresh).
    let index = resolve_index_with_history(
        &current,
        std::slice::from_ref(&previous),
        None,
        Some(&old_token),
    )
    .unwrap();
    assert_eq!(index, 1);
    assert_eq!(current.fences[index].control_id, "uia:email-field");
}

#[rstest]
fn rebind_never_retargets_a_removed_or_ambiguous_element() {
    let before_raw = json!({"root": {
        "runtime_id": "root", "control_type": "ControlType.Window",
        "children": [{
            "runtime_id": "removed", "control_type": "ControlType.Button",
            "name": "Old", "children": []
        }]
    }});
    let (before, previous) = normalize(&before_raw).unwrap();
    let old_token = before["elements"][1]["element_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Current tree has a different element: the old token must be rejected,
    // never silently retargeted to an unrelated control.
    let after_raw = json!({"root": {
        "runtime_id": "root", "control_type": "ControlType.Window",
        "children": [{
            "runtime_id": "new", "control_type": "ControlType.Button",
            "name": "New", "children": []
        }]
    }});
    let (_, current) = normalize(&after_raw).unwrap();
    assert!(
        resolve_index_with_history(
            &current,
            std::slice::from_ref(&previous),
            None,
            Some(&old_token),
        )
        .is_err()
    );
}

#[cfg(windows)]
#[rstest]
fn powershell_credential_policy_is_role_aware_for_non_secret_selection_controls() {
    let _guard = super::policy_fixture_test_guard();
    let mut worker = super::UiaWorker::start().expect("start role-aware policy fixture worker");
    for (control_type, is_password, name, expected_tier, expected_category) in [
        (
            "ControlType.RadioButton",
            false,
            "Yes, I need to provide credentials, accounts, or other info for testers",
            "task_grant",
            "ordinary",
        ),
        (
            "ControlType.TabItem",
            false,
            "Partner Center credentials",
            "task_grant",
            "ordinary",
        ),
        (
            "ControlType.Text",
            false,
            "Does a tester need credentials, accounts, or any other info?",
            "task_grant",
            "ordinary",
        ),
        (
            "ControlType.Edit",
            false,
            "Enter credentials",
            "action_confirmation",
            "credential",
        ),
        (
            "ControlType.Edit",
            false,
            "Authentication code",
            "action_confirmation",
            "credential",
        ),
        (
            "ControlType.CheckBox",
            false,
            "Show password",
            "action_confirmation",
            "credential",
        ),
        (
            "ControlType.Button",
            false,
            "Submit credentials",
            "action_confirmation",
            "credential",
        ),
        (
            "ControlType.RadioButton",
            true,
            "Yes, I need to provide credentials",
            "action_confirmation",
            "credential",
        ),
    ] {
        let facts = json!({
            "is_password": is_password,
            "secret_marker": false,
            "name": name,
            "automation_id": "",
            "class_name": "",
            "control_type": control_type,
        });
        let tier = super::evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "control_policy_tier",
                "facts": facts.clone(),
            }),
        )
        .expect("tier fixture response");
        assert_eq!(
            tier["result"], expected_tier,
            "unexpected tier for {control_type} ({name})"
        );
        let category = super::evaluate_policy_fixture(
            &mut worker,
            json!({
                "operation": "control_policy_category",
                "facts": facts,
            }),
        )
        .expect("category fixture response");
        assert_eq!(
            category["result"], expected_category,
            "unexpected category for {control_type} ({name})"
        );
    }
}

#[cfg(windows)]
#[rstest]
fn batch_target_identity_blocks_positional_reuse_after_mutation() {
    use crate::contracts::UiaError;
    use crate::windows::{
        ensure_batch_target_identity_reusable, map_batch_worker_error,
        retry_read_only_after_backend_failure,
    };

    assert!(ensure_batch_target_identity_reusable(true, false, "uia:path:0/1").is_ok());
    assert!(ensure_batch_target_identity_reusable(true, true, "uia:42.7").is_ok());
    assert!(ensure_batch_target_identity_reusable(false, true, "uia:path:0/1").is_ok());
    assert!(matches!(
        ensure_batch_target_identity_reusable(true, true, "uia:path:0/1"),
        Err(UiaError::StaleSnapshot(_))
    ));

    let retries = std::cell::Cell::new(0);
    let recovered = retry_read_only_after_backend_failure(
        Err::<u32, _>(UiaError::WorkerReplyLost("timed out".into())),
        || {
            retries.set(retries.get() + 1);
            Ok(99)
        },
    );
    assert_eq!(recovered.unwrap(), 99);
    assert_eq!(retries.get(), 1);

    assert!(matches!(
        map_batch_worker_error(UiaError::WorkerReplyLost("lost reply".into())),
        UiaError::CompletionUnknown(_)
    ));
    assert!(matches!(
        map_batch_worker_error(UiaError::BackendUnavailable("startup failed".into())),
        UiaError::BackendUnavailable(_)
    ));
    assert!(matches!(
        map_batch_worker_error(UiaError::OperationFailed("provider refused".into())),
        UiaError::OperationFailed(_)
    ));
}
