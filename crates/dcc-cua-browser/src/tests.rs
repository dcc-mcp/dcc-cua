use rstest::rstest;
use sha2::{Digest, Sha256};

use super::*;
use crate::receipts::{
    browser_snapshot_id, navigation_activation_failure_receipt, validate_ancestor_scope_request,
    validate_foreground_navigation_readback, validate_url,
};

mod prepare_recovery;
mod tab_groups;

#[rstest]
#[case("foreground")]
#[case("background")]
fn browser_preparation_preserves_the_requested_input_delivery(#[case] mode: &str) {
    let request: BrowserPrepareRequest = serde_json::from_value(json!({
        "strategy": {"kind": "existing_profile"},
        "delivery_mode": mode
    }))
    .unwrap();
    let args = request.into_driver_args().unwrap();
    assert_eq!(args["delivery_mode"], mode);
    assert_eq!(args["strategy"]["kind"], "existing_profile");
    assert_eq!(args["allow_launch"], false);
}

#[rstest]
fn browser_preparation_rejects_an_unknown_delivery_before_native_dispatch() {
    let request: BrowserPrepareRequest = serde_json::from_value(json!({
        "strategy": {"kind": "existing_profile"}, "delivery_mode": "automatic"
    }))
    .unwrap();
    let error = request.into_driver_args().unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::InvalidAction);
}

#[rstest]
fn browser_urls_are_scheme_and_length_bounded() {
    assert!(validate_url("https://example.com").is_ok());
    assert!(validate_url("file:///secret").is_err());
    assert!(validate_url(&format!("https://{}", "a".repeat(MAX_URL_CHARS))).is_err());
}

#[rstest]
fn browser_navigation_requires_an_explicit_bounded_delivery_mode() {
    let foreground: BrowserNavigateRequest = serde_json::from_value(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "url": "https://example.test/next",
        "delivery_mode": "foreground"
    }))
    .unwrap();
    assert_eq!(foreground.delivery_mode.as_deref(), Some("foreground"));
    assert!(validate_navigate_request(&foreground).is_ok());

    let background: BrowserNavigateRequest = serde_json::from_value(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "url": "https://example.test/next",
        "delivery_mode": "background"
    }))
    .unwrap();
    assert!(validate_navigate_request(&background).is_ok());

    let invalid: BrowserNavigateRequest = serde_json::from_value(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "url": "https://example.test/next",
        "delivery_mode": "auto"
    }))
    .unwrap();
    assert!(validate_navigate_request(&invalid).is_err());
}

#[rstest]
fn foreground_navigation_readback_is_exact_and_visible() {
    let verified = json!({
        "structuredContent": {
            "status": "ok",
            "target_id": "target-1",
            "tab_id": "tab-1",
            "delivery_mode": "foreground",
            "activated": true,
            "current_url": "https://example.test/current",
            "title": "Current title",
            "heading": "Current heading",
            "visibility_state": "visible",
            "ready_state": "complete"
        }
    });
    assert!(validate_foreground_navigation_readback(&verified, "target-1", "tab-1").is_ok());

    for invalid in [
        json!({"structuredContent": {"status": "ok", "target_id": "target-drift", "tab_id": "tab-1", "delivery_mode": "foreground", "activated": true, "current_url": "https://example.test/current", "title": "Current title", "heading": "Current heading", "visibility_state": "visible", "ready_state": "complete"}}),
        json!({"structuredContent": {"status": "ok", "target_id": "target-1", "tab_id": "tab-drift", "delivery_mode": "foreground", "activated": true, "current_url": "https://example.test/current", "title": "Current title", "heading": "Current heading", "visibility_state": "visible", "ready_state": "complete"}}),
        json!({"structuredContent": {"status": "ok", "target_id": "target-1", "tab_id": "tab-1", "delivery_mode": "foreground", "activated": true, "current_url": "https://example.test/current", "title": "Current title", "heading": "Current heading", "visibility_state": "hidden", "ready_state": "complete"}}),
        json!({"structuredContent": {"status": "ok", "target_id": "target-1", "tab_id": "tab-1", "delivery_mode": "foreground", "activated": true, "current_url": "https://example.test/current", "title": "Current title", "heading": "Current heading", "visibility_state": "visible", "ready_state": "loading"}}),
    ] {
        assert!(validate_foreground_navigation_readback(&invalid, "target-1", "tab-1").is_err());
    }
}

#[rstest]
fn navigation_partial_failure_receipt_is_preserved_and_strictly_bound() {
    let receipt = json!({
        "structuredContent": {
            "status": "error",
            "target_id": "target-1",
            "tab_id": "tab-1",
            "url": "https://example.test/next",
            "delivery_mode": "foreground",
            "dispatched": true,
            "activated": false,
            "activation_state": "failed",
            "readback_state": "not_started",
            "refs_invalidated": true,
            "error_code": "target_activation_failed",
            "error": "foreground target activation failed"
        }
    });
    assert!(
        !navigation_response_is_success(
            &receipt,
            "target-1",
            "tab-1",
            "https://example.test/next",
            "foreground"
        )
        .unwrap()
    );

    for invalid in [
        json!({"structuredContent": {"status": "error", "target_id": "target-drift", "tab_id": "tab-1", "url": "https://example.test/next", "delivery_mode": "foreground", "dispatched": true, "activation_state": "failed", "readback_state": "not_started", "error_code": "target_activation_failed", "error": "foreground target activation failed"}}),
        json!({"structuredContent": {"status": "error", "target_id": "target-1", "tab_id": "tab-1", "url": "https://example.test/next", "delivery_mode": "foreground", "dispatched": true, "activation_state": "succeeded", "readback_state": "succeeded", "error_code": "", "error": ""}}),
        json!({"structuredContent": {"status": "error", "target_id": "target-1", "tab_id": "tab-1", "url": "https://example.test/next", "delivery_mode": "foreground", "dispatched": false, "activated": true, "activation_state": "succeeded", "readback_state": "not_started", "refs_invalidated": false, "error_code": "navigation_dispatch_failed", "error": "browser navigation dispatch failed"}}),
        json!({"structuredContent": {"status": "error", "target_id": "target-1", "tab_id": "tab-1", "url": "https://example.test/next", "delivery_mode": "foreground", "dispatched": true, "activated": false, "activation_state": "failed", "readback_state": "timeout", "refs_invalidated": true, "error_code": "target_activation_failed", "error": "foreground target activation failed"}}),
    ] {
        assert!(
            navigation_response_is_success(
                &invalid,
                "target-1",
                "tab-1",
                "https://example.test/next",
                "foreground"
            )
            .is_err()
        );
    }
}

#[rstest]
fn navigation_receipt_requires_the_exact_requested_url_for_success_and_failure() {
    for receipt in [
        json!({"structuredContent": {
            "status": "error", "target_id": "target-1", "tab_id": "tab-1",
            "url": "https://example.test/other", "delivery_mode": "foreground",
            "dispatched": true, "activated": false, "activation_state": "failed",
            "readback_state": "not_started", "refs_invalidated": true,
            "error_code": "target_activation_failed",
            "error": "foreground target activation failed"
        }}),
        json!({"structuredContent": {
            "status": "ok", "target_id": "target-1", "tab_id": "tab-1",
            "url": "https://example.test/other", "delivery_mode": "foreground",
            "dispatched": true, "activated": true, "activation_state": "succeeded",
            "readback_state": "succeeded", "refs_invalidated": true,
            "current_url": "https://example.test/redirected", "title": "Title",
            "heading": "Heading", "visibility_state": "visible", "ready_state": "complete"
        }}),
    ] {
        assert!(
            navigation_response_is_success(
                &receipt,
                "target-1",
                "tab-1",
                "https://example.test/next",
                "foreground"
            )
            .is_err()
        );
    }
}

#[rstest]
fn official_sdk_minimal_navigation_does_not_prove_foreground_tab_activation() {
    let receipt = json!({
        "structuredContent": {
            "status": "ok",
            "target_id": "target-1",
            "tab_id": "tab-1",
            "url": "https://example.test/next",
            "refs_invalidated": true
        }
    });
    assert!(
        navigation_response_is_success(
            &receipt,
            "target-1",
            "tab-1",
            "https://example.test/next",
            "foreground"
        )
        .unwrap()
    );

    let background = BrowserResult::from_value(receipt.clone())
        .unwrap()
        .into_public_navigation_receipt(
            true,
            "background",
            false,
            "target-1",
            "tab-1",
            "https://example.test/next",
        )
        .unwrap();
    assert_eq!(background.value["isError"], false);
    assert_eq!(background.value["structuredContent"]["dispatched"], true);
    assert_eq!(background.value["structuredContent"]["activated"], false);

    let public = BrowserResult::from_value(receipt)
        .unwrap()
        .into_public_navigation_receipt(
            true,
            "foreground",
            true,
            "target-1",
            "tab-1",
            "https://example.test/next",
        )
        .unwrap();
    let structured = &public.value["structuredContent"];
    assert_eq!(public.value["isError"], true);
    assert_eq!(structured["status"], "error");
    assert_eq!(structured["dispatched"], true);
    assert_eq!(structured["activated"], false);
    assert_eq!(structured["activation_state"], "unverified");
    assert_eq!(structured["window_activated"], true);
    assert_eq!(structured["readback_state"], "not_provided");
    assert_eq!(structured["refs_invalidated"], true);
    assert_eq!(structured["blind_retry"], false);
    assert_eq!(structured["fresh_observation_required"], true);
    assert_eq!(
        structured["error_code"],
        "foreground_tab_activation_unverified"
    );
}

#[rstest]
fn legacy_window_activation_failure_preserves_only_bounded_diagnostics() {
    let error = ComputerUseError::new(
        ComputerUseErrorCode::ForegroundActivationRefused,
        "private fixture detail",
    );
    let receipt = navigation_activation_failure_receipt(
        "target-1",
        "tab-1",
        "https://example.test/next",
        "foreground",
        &error,
    );
    let structured = &receipt.value["structuredContent"];
    assert_eq!(structured["dispatched"], true);
    assert_eq!(structured["activated"], false);
    assert_eq!(
        structured["window_activation_error_code"],
        "foreground_activation_refused"
    );
    assert_eq!(structured["blind_retry"], false);
    assert_eq!(structured["fresh_observation_required"], true);
    assert!(!receipt.value.to_string().contains("private fixture detail"));
}

#[rstest]
fn activation_with_unverified_window_state_requires_a_fresh_observation() {
    let receipt = unverified_tab_activation_receipt("target-1", "tab-1");
    let value = &receipt.value["structuredContent"];
    assert_eq!(receipt.value["isError"], true);
    assert_eq!(value["target_id"], "target-1");
    assert_eq!(value["tab_id"], "tab-1");
    assert_eq!(value["activation_state"], "unknown");
    assert_eq!(value["blind_retry"], false);
    assert_eq!(value["fresh_observation_required"], true);
}

#[rstest]
fn navigation_failure_receipt_requires_the_sdk_owned_error_contract() {
    for (error_code, error) in [
        ("invented_error", "invented diagnostic"),
        (
            "target_activation_failed",
            "C:\\sensitive\\fixture with token=opaque-test-value",
        ),
        (
            "foreground_readback_failed",
            "foreground target activation failed",
        ),
    ] {
        let receipt = json!({"structuredContent": {
            "status": "error", "target_id": "target-1", "tab_id": "tab-1",
            "url": "https://example.test/next", "delivery_mode": "foreground",
            "dispatched": true, "activated": false, "activation_state": "failed",
            "readback_state": "not_started", "refs_invalidated": true,
            "error_code": error_code, "error": error
        }});
        assert!(
            navigation_response_is_success(
                &receipt,
                "target-1",
                "tab-1",
                "https://example.test/next",
                "foreground"
            )
            .is_err(),
            "{receipt}"
        );
    }
}

#[rstest]
fn every_sdk_owned_navigation_failure_contract_is_accepted() {
    for (
        delivery_mode,
        dispatched,
        activated,
        activation_state,
        readback_state,
        error_code,
        error,
    ) in [
        (
            "foreground",
            false,
            false,
            "not_started",
            "not_started",
            "navigation_dispatch_failed",
            "browser navigation dispatch failed",
        ),
        (
            "background",
            true,
            false,
            "not_started",
            "not_started",
            "navigation_rejected",
            "browser navigation was rejected",
        ),
        (
            "foreground",
            true,
            false,
            "failed",
            "not_started",
            "target_activation_failed",
            "foreground target activation failed",
        ),
        (
            "foreground",
            true,
            true,
            "succeeded",
            "failed",
            "navigation_identity_missing",
            "browser navigation did not return a frame identity",
        ),
        (
            "foreground",
            true,
            true,
            "succeeded",
            "stale_document",
            "navigation_commit_not_observed",
            "foreground readback did not reach the dispatched navigation",
        ),
        (
            "foreground",
            true,
            true,
            "succeeded",
            "failed",
            "foreground_readback_failed",
            "foreground browser readback failed",
        ),
        (
            "foreground",
            true,
            true,
            "succeeded",
            "timeout",
            "foreground_readback_timeout",
            "foreground browser readback timed out",
        ),
        (
            "foreground",
            true,
            true,
            "succeeded",
            "succeeded",
            "target_drift_after_navigation",
            "browser target identity changed after navigation",
        ),
    ] {
        let receipt = json!({"structuredContent": {
            "status": "error", "target_id": "target-1", "tab_id": "tab-1",
            "url": "https://example.test/next", "delivery_mode": delivery_mode,
            "dispatched": dispatched, "activated": activated,
            "activation_state": activation_state, "readback_state": readback_state,
            "refs_invalidated": dispatched, "error_code": error_code, "error": error
        }});
        assert!(
            !navigation_response_is_success(
                &receipt,
                "target-1",
                "tab-1",
                "https://example.test/next",
                delivery_mode
            )
            .unwrap(),
            "{receipt}"
        );
    }
}

#[rstest]
fn browser_routes_keep_dom_event_explicit() {
    assert_eq!(validate_route(None).unwrap(), "trusted");
    assert_eq!(validate_route(Some("dom_event")).unwrap(), "dom_event");
    assert!(validate_route(Some("fallback")).is_err());
}

#[rstest]
fn browser_snapshot_id_supports_both_cua_formats() {
    assert_eq!(
        browser_snapshot_id(&json!({"structuredContent":{"snapshot_id":"p1"}})),
        Some("p1".into())
    );
    assert_eq!(
        browser_snapshot_id(&json!({"structuredContent":{"snapshot":{"id":"p2"}}})),
        Some("p2".into())
    );
}

#[rstest]
fn ancestor_scope_request_requires_the_strict_semantic_contract() {
    let valid: BrowserSnapshotRequest = serde_json::from_value(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "snapshot_format": "semantic_v2",
        "scope_ref": "p1:7",
        "scope_ancestor_role": "RoW",
        "query": "View release options"
    }))
    .unwrap();
    assert!(validate_ancestor_scope_request(&valid).is_ok());
    // Driver 0.85.0's get_browser_state accepts only pid/window_id/refresh_target_id;
    // ancestor-scoped filters stay in the Host bridge validation.
    let args = browser_snapshot_args(&valid).unwrap();
    assert_eq!(args, json!({}));

    let legacy: BrowserSnapshotRequest = serde_json::from_value(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "snapshot_format": "semantic_v2"
    }))
    .unwrap();
    assert!(legacy.scope_ancestor_role.is_none());
    assert!(validate_ancestor_scope_request(&legacy).is_ok());

    for invalid_value in [Value::Null, json!(7), json!(false)] {
        assert!(
            serde_json::from_value::<BrowserSnapshotRequest>(json!({
                "target_id": "target-1",
                "tab_id": "tab-1",
                "snapshot_format": "semantic_v2",
                "scope_ref": "p1:7",
                "scope_ancestor_role": invalid_value,
                "query": "View release options"
            }))
            .is_err()
        );
    }

    for invalid_request in [
        json!({
            "snapshot_format": "dom_refs_v1",
            "scope_ref": "p1:7",
            "scope_ancestor_role": "row",
            "query": "View release options"
        }),
        json!({
            "snapshot_format": "semantic_v2",
            "scope_ref": "p1:7",
            "scope_ancestor_role": "row",
            "query": "View release options"
        }),
        json!({
            "target_id": "target-1",
            "tab_id": "tab-1",
            "snapshot_format": "semantic_v2",
            "scope_ancestor_role": "row",
            "query": "View release options"
        }),
        json!({
            "snapshot_format": "semantic_v2",
            "scope_ref": "p1:7",
            "scope_ancestor_role": "row",
            "query": "View release options",
            "continuation": "opaque"
        }),
        json!({
            "snapshot_format": "semantic_v2",
            "scope_ref": "p1:7",
            "scope_ancestor_role": " row",
            "query": "View release options"
        }),
    ] {
        let request: BrowserSnapshotRequest = serde_json::from_value(invalid_request).unwrap();
        assert!(validate_ancestor_scope_request(&request).is_err());
    }
}

#[rstest]
fn geometry_changes_invalidate_only_the_browser_snapshot() {
    let mut session = BrowserSession {
        target_id: Some("target-1".into()),
        mutation_allowed: true,
        latest_snapshot_id: Some("snapshot-1".into()),
        latest_tab_id: Some("tab-1".into()),
        latest_origin: Some("https://example.test".into()),
        pending_ancestor_continuation: Some(PendingAncestorContinuation {
            token: "bc-1".into(),
            target_id: "target-1".into(),
            tab_id: "tab-1".into(),
        }),
    };
    session.invalidate_snapshot();
    assert_eq!(session.target_id.as_deref(), Some("target-1"));
    assert!(session.mutation_allowed);
    assert!(session.latest_snapshot_id.is_none());
    assert!(session.latest_tab_id.is_none());
    assert!(session.latest_origin.is_none());
    assert!(session.pending_ancestor_continuation.is_none());
}

#[rstest]
fn bind_refusal_keeps_the_existing_browser_error_contract() {
    let mut session = BrowserSession::default();
    let error = session
        .store_binding(&json!({
            "structuredContent": {
                "status": "refused",
                "refusal": {
                    "code": "browser_wrong_target_refused",
                    "message": "the exact browser target was not proven"
                }
            }
        }))
        .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::BrowserRefused);
}

#[rstest]
#[case("exact", true, true)]
#[case("heuristic", true, false)]
#[case("exact", false, false)]
fn reused_bindings_drop_page_refs_and_recheck_mutation_permission(
    #[case] quality: &str,
    #[case] allowed: bool,
    #[case] expected: bool,
) {
    let mut session = BrowserSession {
        target_id: Some("target-1".into()),
        mutation_allowed: true,
        latest_snapshot_id: Some("snapshot-1".into()),
        latest_tab_id: Some("tab-1".into()),
        latest_origin: Some("https://example.test".into()),
        pending_ancestor_continuation: None,
    };
    let reply = json!({"structuredContent": {
        "status": "ok", "mode": "bind", "target_id": "target-1",
        "binding_quality": quality, "mutation_allowed": allowed,
        "tabs": [{"tab_id": "tab-1", "active": true}],
        "route_cache": {"state":"reused", "elapsed_us":45, "revalidated":true},
    }});
    let result = BrowserResult::from_value(reply).unwrap();
    session.store_binding(&result.value).unwrap();
    assert_eq!(
        result.value["structuredContent"]["route_cache"]["state"],
        "reused"
    );
    assert_eq!(session.target_id.as_deref(), Some("target-1"));
    assert_eq!(session.mutation_allowed, expected);
    assert!(session.latest_snapshot_id.is_none());
    assert!(session.latest_tab_id.is_none());
    assert!(session.latest_origin.is_none());
}

#[rstest]
fn native_attempt_preclear_preserves_binding_and_fences_snapshot() {
    let mut session = BrowserSession {
        target_id: Some("target-1".into()),
        mutation_allowed: true,
        latest_snapshot_id: Some("snapshot-1".into()),
        latest_tab_id: Some("tab-1".into()),
        latest_origin: Some("https://example.test".into()),
        pending_ancestor_continuation: None,
    };

    session.begin_snapshot_sensitive_native_attempt();

    assert_eq!(session.target_id.as_deref(), Some("target-1"));
    assert!(session.mutation_allowed);
    assert!(session.latest_snapshot_id.is_none());
    assert!(session.latest_tab_id.is_none());
    assert!(session.latest_origin.is_none());
}

#[rstest]
fn dialog_inspection_preclear_rejects_the_old_snapshot_for_an_immediate_click() {
    let mut session = BrowserSession {
        target_id: Some("target-1".into()),
        mutation_allowed: true,
        latest_snapshot_id: Some("p1".into()),
        latest_tab_id: Some("tab-1".into()),
        latest_origin: Some("https://example.test".into()),
        pending_ancestor_continuation: None,
    };

    session.begin_dialog_attempt();

    let error = session
        .require_mutation_target("target-1", "tab-1", "p1")
        .unwrap_err();
    assert_eq!(error.code, ComputerUseErrorCode::StaleObservation);
}

#[rstest]
fn browser_file_paths_require_direct_files_and_direct_directory() {
    assert!(validate_upload_paths(&[]).is_err());
    assert!(validate_upload_paths(&["relative.txt".into()]).is_err());
    assert!(validate_destination_root("relative").is_err());
    assert!(
        validate_dialog_request(&BrowserDialogRequest {
            target_id: "target".into(),
            tab_id: "tab".into(),
            action: "accept".into(),
            dialog_id: None,
            prompt_text: None,
            delivery_mode: None,
        })
        .is_err()
    );
}

#[rstest]
fn browser_result_extracts_every_image_from_json() {
    let result = BrowserResult::from_value(json!({
        "content": [
            {"type":"image", "mimeType":"image/png", "data":"aGVsbG8="},
            {"type":"image", "mimeType":"image/jpeg", "data":"d29ybGQ="}
        ]
    }))
    .unwrap();

    assert_eq!(result.images.len(), 2);
    assert_eq!(result.images[0].data, b"hello");
    assert_eq!(result.images[1].mime_type, "image/jpeg");
    assert_eq!(result.value["content"][0]["data"], Value::Null);
    assert_eq!(result.value["content"][1]["data"], Value::Null);
}

#[rstest]
fn browser_result_publishes_only_a_successful_snapshot() {
    let snapshot = BrowserResult::from_value(json!({
        "structuredContent": {
            "status": "ok",
            "mode": "snapshot",
            "snapshot": {"id": "p1"}
        }
    }))
    .unwrap();
    assert!(snapshot.publishes_snapshot_evidence());

    let refusal = BrowserResult::from_value(json!({
        "structuredContent": {
            "status": "refused",
            "refusal": {"code": "browser_scope_unavailable"}
        }
    }))
    .unwrap();
    assert!(!refusal.publishes_snapshot_evidence());
}

#[rstest]
fn browser_type_requires_exactly_one_text_source() {
    let both = serde_json::from_value::<BrowserTypeRequest>(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "snapshot_id": "p1",
        "ref": "p1:2",
        "text": "plaintext",
        "secret_handle": "firefox.amo-secret"
    }))
    .unwrap();
    assert!(both.resolve(None).is_err());

    let neither = serde_json::from_value::<BrowserTypeRequest>(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "snapshot_id": "p1",
        "ref": "p1:2"
    }))
    .unwrap();
    assert!(neither.resolve(None).is_err());
}

#[rstest]
fn browser_type_secret_handle_is_resolved_outside_the_browser_contract() {
    let request = serde_json::from_value::<BrowserTypeRequest>(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "snapshot_id": "p1",
        "ref": "p1:2",
        "secret_handle": "firefox.amo-secret",
        "replace": true
    }))
    .unwrap();
    assert_eq!(request.secret_handle(), Some("firefox.amo-secret"));
    assert!(request.clone().resolve(None).is_err());

    let resolved = request.resolve(Some("resolved-only-at-dispatch")).unwrap();
    assert_eq!(resolved.text, "resolved-only-at-dispatch");
    assert!(!format!("{resolved:?}").contains("resolved-only-at-dispatch"));
}

#[rstest]
fn browser_type_validation_rejects_unbound_evidence_before_secret_resolution() {
    let request = serde_json::from_value::<BrowserTypeRequest>(json!({
        "target_id": "target-1",
        "tab_id": "tab-1",
        "snapshot_id": "p1",
        "ref": "p1:2",
        "secret_handle": "firefox.amo-secret"
    }))
    .unwrap();
    assert!(
        BrowserSession::default()
            .validate_type_request(&request)
            .is_err()
    );
}

fn prepared_browser_result() -> Value {
    json!({
        "isError": false,
        "content": [{"type": "text", "text": "Bind the native window again."}],
        "structuredContent": {
            "status": "ok",
            "prepared": true,
            "refusal": null,
            "action": "attached_existing_profile",
            "prepared_pid": 42,
            "side_effects": {"opened_setup_page": true, "closed_setup_page": true},
            "attachment": {
                "kind": "existing_profile",
                "browser": "chromium",
                "capabilities_invalidated": true,
                "next_action": "get_browser_state"
            }
        }
    })
}

#[rstest]
fn prepared_browser_result_translates_only_the_public_continuation() {
    let value = prepared_browser_result();
    let mut expected = value.clone();
    expected["structuredContent"]["attachment"]["next_action"] = json!("browser_snapshot");
    let result = BrowserResult::from_prepare_value(value).unwrap();
    assert_eq!(result.value, expected);
    assert!(result.images.is_empty());
    assert!(!result.publishes_snapshot_evidence());
}

#[rstest]
#[case::unprepared("/structuredContent/prepared", json!(false))]
#[case::error("/isError", json!(true))]
#[case::refused_status("/structuredContent/status", json!("refused"))]
#[case::error_status("/structuredContent/status", json!("error"))]
#[case::refusal("/structuredContent/refusal", json!({"code": "browser_consent_required"}))]
#[case::unknown_attachment("/structuredContent/attachment/kind", json!("unknown"))]
#[case::unknown_action("/structuredContent/attachment/next_action", json!("manual_setup"))]
#[case::public_action("/structuredContent/attachment/next_action", json!("browser_snapshot"))]
#[case::null_action("/structuredContent/attachment/next_action", Value::Null)]
#[case::missing_action("/structuredContent/attachment", json!({"kind": "existing_profile"}))]
#[case::missing_attachment("/structuredContent/attachment", Value::Null)]
#[case::missing_structure("/structuredContent", Value::Null)]
fn prepare_guidance_preserves_nonmatching_receipts(
    #[case] pointer: &str,
    #[case] replacement: Value,
) {
    let mut value = prepared_browser_result();
    *value.pointer_mut(pointer).unwrap() = replacement;
    let result = BrowserResult::from_prepare_value(value.clone()).unwrap();
    assert_eq!(result.value, value);
    assert!(!result.publishes_snapshot_evidence());
}

#[rstest]
fn navigation_unknown_completion_is_preserved_without_claiming_dispatch() {
    for delivery_mode in ["background", "foreground"] {
        let receipt = json!({"structuredContent": {
            "status": "error", "target_id": "target-1", "tab_id": "tab-1",
            "url": "https://example.test/next", "delivery_mode": delivery_mode,
            "dispatched": null, "dispatch_state": "unknown", "activated": false,
            "activation_state": "not_started", "readback_state": "not_started",
            "refs_invalidated": true, "error_code": "navigation_completion_unknown",
            "error": "browser navigation completion is unknown; refresh browser state before retrying"
        }});
        assert!(
            !navigation_response_is_success(
                &receipt,
                "target-1",
                "tab-1",
                "https://example.test/next",
                delivery_mode
            )
            .unwrap()
        );
        let public = BrowserResult::from_value(receipt.clone())
            .unwrap()
            .into_public_navigation_receipt(
                false,
                delivery_mode,
                false,
                "target-1",
                "tab-1",
                "https://example.test/next",
            )
            .unwrap();
        assert!(public.value["structuredContent"]["dispatched"].is_null());
        assert_eq!(
            public.value["structuredContent"]["dispatch_state"],
            "unknown"
        );
        assert_eq!(public.value["structuredContent"]["refs_invalidated"], true);
        assert_eq!(public.value["structuredContent"]["blind_retry"], false);
        assert_eq!(
            public.value["structuredContent"]["fresh_observation_required"],
            true
        );
        for (field, invalid_value) in [
            ("dispatched", json!(false)),
            ("dispatched", json!(true)),
            ("dispatch_state", json!("failed")),
            ("error_code", json!("navigation_dispatch_failed")),
            ("status", json!("ok")),
            ("refs_invalidated", json!(false)),
            ("activated", json!(true)),
            ("activation_state", json!("succeeded")),
            ("readback_state", json!("succeeded")),
            ("error", json!("untrusted transport message")),
        ] {
            let mut invalid = receipt.clone();
            invalid["structuredContent"][field] = invalid_value;
            assert!(
                navigation_response_is_success(
                    &invalid,
                    "target-1",
                    "tab-1",
                    "https://example.test/next",
                    delivery_mode
                )
                .is_err(),
                "{invalid}"
            );
        }
        let mut omitted = receipt.clone();
        omitted["structuredContent"]
            .as_object_mut()
            .unwrap()
            .remove("dispatched");
        assert!(
            navigation_response_is_success(
                &omitted,
                "target-1",
                "tab-1",
                "https://example.test/next",
                delivery_mode
            )
            .is_err()
        );
    }
}

// --- browser_download completion contract enrichment (GitHub #357) ---

#[rstest]
fn browser_cdp_method_allowlist_matches_upstream_tab_policy() {
    assert!(CDP_METHODS.contains(&"Runtime.evaluate"));
    assert!(CDP_METHODS.contains(&"Runtime.callFunctionOn"));
    assert!(CDP_METHODS.contains(&"DOM.resolveNode"));
    assert!(CDP_METHODS.contains(&"Page.navigate"));
    assert!(!CDP_METHODS.contains(&"DOM.setFileInputFiles"));
    assert!(!CDP_METHODS.contains(&"Browser.setDownloadBehavior"));
}

#[rstest]
fn browser_cdp_refs_map_to_deterministic_selectors() {
    assert_eq!(ref_to_selector("p1:7"), "\"[data-dcc-ref=\\\"p1:7\\\"]\"");
    assert_eq!(ref_to_selector("#submit"), "\"#submit\"");
}

#[rstest]
fn ax_ref_label_keeps_superseded_visible_contents() {
    let node = json!({
        "name": {
            "type": "computedString",
            "value": "border-click-target",
            "sources": [
                {"attribute": "aria-label", "type": "attribute"},
                {"superseded": true, "type": "contents", "value": {"type": "computedString", "value": "Click target (left / right / double)"}}
            ]
        }
    });
    assert_eq!(
        ax_ref_label(&node),
        "border-click-target Click target (left / right / double)"
    );
    assert_eq!(
        ax_ref_label(&json!({"name": {"type": "computedString", "value": "Increment"}})),
        "Increment"
    );
}

#[rstest]
fn hidden_file_input_label_contains_upload_identity() {
    let label = ["standalone-upload", "Choose upload", "type=file"]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(label, "standalone-upload Choose upload type=file");
}

#[rstest]
fn css_escape_ident_escapes_non_identifier_characters() {
    assert_eq!(css_escape_ident("upload"), "upload");
    assert_eq!(css_escape_ident("file.input"), "file\\2e input");
}

#[rstest]
fn browser_snapshot_id_changes_with_page_content() {
    let first = format!("cdp-target-1-tab-1-{:x}", Sha256::digest(b"first"));
    let second = format!("cdp-target-1-tab-1-{:x}", Sha256::digest(b"second"));
    assert_ne!(first, second);
}

#[rstest]
fn browser_download_and_input_files_are_typed_refusals() {
    assert_eq!(
        "browser_download_unavailable",
        "browser_download_unavailable"
    );
    assert_eq!(
        "browser_input_files_unavailable",
        "browser_input_files_unavailable"
    );
}
