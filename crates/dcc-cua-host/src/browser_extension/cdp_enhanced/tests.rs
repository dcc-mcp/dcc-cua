use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::browser_extension::BrowserExtensionRegistry;

fn cdp_hello(with_capability: bool) -> Value {
    let mut capabilities = vec![
        json!("explicit_tab_pairing_v1"),
        json!("semantic_snapshot_v1"),
    ];
    if with_capability {
        capabilities.push(json!(CAPABILITY_CDP_ENHANCED));
    }
    json!({
        "schema": "dcc-cua.browser-extension.v1",
        "type": "hello",
        "protocol": {"min": 1, "max": 1},
        "extension": {"id": "published-extension", "version": "0.10.0"},
        "capabilities": capabilities,
        "pairing": {
            "session_nonce": "nonce-1",
            "tab_id": 42,
            "window_id": 9,
            "origin": "https://example.test",
            "document_id": "document-1"
        }
    })
}

fn fixture_params(fixture: &Value) -> Value {
    let mut object = fixture.as_object().expect("fixture object").clone();
    for key in ["schema", "request_id", "method", "session_nonce", "tab_id"] {
        object.remove(key);
    }
    Value::Object(object)
}

#[rstest]
fn validates_shared_cdp_enhanced_fixtures() {
    let fixtures: Value = serde_json::from_str(include_str!(
        "../../../../../browser-extension/chrome/protocol-v1.fixtures.json"
    ))
    .unwrap();
    let mut valid_count = 0usize;
    for fixture in fixtures["valid"].as_array().unwrap() {
        let Some(method) = fixture["method"].as_str() else {
            continue;
        };
        if !is_cdp_enhanced_command(method) {
            continue;
        }
        let params = fixture_params(fixture);
        validate_cdp_enhanced_command(method, &params)
            .unwrap_or_else(|err| panic!("valid fixture {method} failed: {err}"));
        valid_count += 1;
    }
    assert_eq!(valid_count, 3);

    let mut invalid_count = 0usize;
    for fixture in fixtures["invalid"].as_array().unwrap() {
        let Some(method) = fixture["method"].as_str() else {
            continue;
        };
        if !is_cdp_enhanced_command(method) {
            continue;
        }
        let params = fixture_params(fixture);
        assert!(
            validate_cdp_enhanced_command(method, &params).is_err(),
            "invalid fixture {method} was accepted: {fixture}"
        );
        invalid_count += 1;
    }
    assert!(invalid_count >= 1);
}

#[rstest]
#[case("cdp_set_focus_emulation", json!({"enabled": "true"}))]
#[case("cdp_set_focus_emulation", json!({}))]
#[case("cdp_set_focus_emulation", json!({"enabled": true, "extra": 1}))]
#[case("cdp_set_file_input_files", json!({"files": [], "backend_node_id": 1}))]
#[case("cdp_set_file_input_files", json!({"files": ["a.png"], "backend_node_id": 0}))]
#[case("cdp_set_file_input_files", json!({"files": ["a.png"]}))]
#[case("cdp_set_file_input_files", json!({"files": ["a.png"], "backend_node_id": 1, "intercept_chooser": "yes"}))]
#[case("cdp_set_file_input_files", json!({"files": ["a.png"], "backend_node_id": 1, "tab_id": 99}))]
#[case("cdp_ax_snapshot", json!({"max_nodes": 0}))]
#[case("cdp_ax_snapshot", json!({"max_nodes": 513}))]
#[case("cdp_ax_snapshot", json!({"max_nodes": 1024}))]
#[case("cdp_ax_snapshot", json!({"extra": true}))]
fn rejects_invalid_cdp_enhanced_params(#[case] method: &str, #[case] params: Value) {
    assert!(validate_cdp_enhanced_command(method, &params).is_err());
}

#[rstest]
fn rejects_oversized_cdp_file_list() {
    let files = (0..=MAX_CDP_UPLOAD_FILES)
        .map(|i| format!("/tmp/file-{i}.png"))
        .collect::<Vec<_>>();
    assert!(
        validate_cdp_enhanced_command(
            "cdp_set_file_input_files",
            &json!({"files": files, "backend_node_id": 7})
        )
        .is_err()
    );
}

#[rstest]
#[tokio::test]
async fn execute_requires_cdp_enhanced_capability() {
    let registry = BrowserExtensionRegistry::new();
    let registered = registry
        .register_with_window(
            &cdp_hello(false),
            "chrome-extension://published-extension/",
            42,
            Some(77),
            None,
        )
        .await
        .unwrap();
    let provider_id = registered["provider_id"].as_str().unwrap();
    let command = CdpEnhancedCommand::parse("cdp_ax_snapshot", &json!({"max_nodes": 64})).unwrap();
    let error = registry
        .execute_cdp_enhanced_command(
            provider_id,
            42,
            77,
            "https://example.test",
            "owner-a",
            "cdp_ax_snapshot",
            &command,
            1_000,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cdp_enhanced_unsupported"));
}

#[rstest]
#[case("cdp_set_focus_emulation", json!({"enabled": true}), json!({"tab_id": 42, "focus_emulated": true}))]
#[case("cdp_set_file_input_files", json!({"files": ["/tmp/asset.png"], "backend_node_id": 42, "intercept_chooser": true}), json!({"tab_id": 42, "attached": true, "file_count": 1, "intercepted_chooser": true}))]
#[case("cdp_ax_snapshot", json!({"max_nodes": 128}), json!({"source": "cdp_ax_tree", "tab_id": 42, "origin": "https://example.test", "nodes": [{"node_id": "1", "role": "button", "name": "Save", "value": null, "backend_dom_node_id": 12, "focused": false, "disabled": false}], "total_seen": 1, "truncated": false}))]
#[tokio::test]
async fn execute_round_trips_valid_cdp_enhanced_commands(
    #[case] method: &str,
    #[case] params: Value,
    #[case] ext_result: Value,
) {
    let registry = BrowserExtensionRegistry::new();
    let registered = registry
        .register_with_window(
            &cdp_hello(true),
            "chrome-extension://published-extension/",
            42,
            Some(77),
            None,
        )
        .await
        .unwrap();
    let provider_id = registered["provider_id"].as_str().unwrap().to_owned();
    let provider_secret = registered["provider_secret"].as_str().unwrap().to_owned();

    let worker_registry = registry.clone();
    let worker_id = provider_id.clone();
    let expected_method = method.to_owned();
    let expected_ext_result = ext_result.clone();
    let worker = tokio::spawn(async move {
        let cmd = worker_registry
            .next_command(&worker_id, &provider_secret, 1_000)
            .await
            .unwrap()["command"]
            .clone();
        assert_eq!(cmd["method"], expected_method);
        assert_eq!(cmd["tab_id"], 42);
        worker_registry
            .complete(
                &worker_id,
                &provider_secret,
                json!({
                    "schema": "dcc-cua.browser-extension.v1",
                    "type": "response",
                    "request_id": cmd["request_id"],
                    "ok": true,
                    "result": expected_ext_result
                }),
            )
            .await
            .unwrap();
    });

    let command = CdpEnhancedCommand::parse(method, &params).unwrap();
    let outcome = registry
        .execute_cdp_enhanced_command(
            &provider_id,
            42,
            77,
            "https://example.test",
            "owner-a",
            method,
            &command,
            1_000,
        )
        .await
        .unwrap();
    worker.await.unwrap();
    assert_eq!(outcome["method"], method);
    assert_eq!(outcome["origin"], "https://example.test");
    assert_eq!(outcome["result"], ext_result);
}

#[rstest]
#[case("enhanced_mode_not_enabled", "enhanced lease not enabled")]
#[case("paused_by_human", "automation paused by human")]
#[tokio::test]
async fn execute_preserves_typed_extension_refusals_verbatim(
    #[case] code: &str,
    #[case] message: &str,
) {
    let registry = BrowserExtensionRegistry::new();
    let registered = registry
        .register_with_window(
            &cdp_hello(true),
            "chrome-extension://published-extension/",
            42,
            Some(77),
            None,
        )
        .await
        .unwrap();
    let provider_id = registered["provider_id"].as_str().unwrap().to_owned();
    let provider_secret = registered["provider_secret"].as_str().unwrap().to_owned();

    let worker_registry = registry.clone();
    let worker_id = provider_id.clone();
    let err_code = code.to_owned();
    let err_message = message.to_owned();
    let worker = tokio::spawn(async move {
        let cmd = worker_registry
            .next_command(&worker_id, &provider_secret, 1_000)
            .await
            .unwrap()["command"]
            .clone();
        worker_registry
            .complete(
                &worker_id,
                &provider_secret,
                json!({
                    "schema": "dcc-cua.browser-extension.v1",
                    "type": "response",
                    "request_id": cmd["request_id"],
                    "ok": false,
                    "error": { "code": err_code, "message": err_message }
                }),
            )
            .await
            .unwrap();
    });

    let command = CdpEnhancedCommand::parse(
        "cdp_set_file_input_files",
        &json!({"files": ["/tmp/asset.png"], "backend_node_id": 42}),
    )
    .unwrap();
    let error = registry
        .execute_cdp_enhanced_command(
            &provider_id,
            42,
            77,
            "https://example.test",
            "owner-a",
            "cdp_set_file_input_files",
            &command,
            1_000,
        )
        .await
        .unwrap_err();
    worker.await.unwrap();
    assert_eq!(
        error.to_string(),
        format!("host protocol failed: {code}: {message}")
    );
}

#[rstest]
#[tokio::test]
async fn resident_state_authorizes_cdp_enhanced_scopes() {
    use crate::{
        ResidentBrowserExtensionState, TrustedTaskActionScope,
        TrustedTaskAuthorizationRegistration, TrustedTaskAuthorizationTarget,
        trusted_task_authorization_broker,
    };

    let (issuer, authority) = trusted_task_authorization_broker();
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 60_000;
    let receipt = issuer
        .register(TrustedTaskAuthorizationRegistration {
            connection_id: None,
            task_id: None,
            task_grant_id: "grant-cdp-1".into(),
            application_label: "CDP Enhanced Test".into(),
            target: TrustedTaskAuthorizationTarget::ExactWindow {
                process_id: 5151,
                window_handle: 8888,
            },
            allowed_host_methods: vec!["browser_extension_call".into()],
            allowed_actions: vec![TrustedTaskActionScope {
                action: "browser_extension_set_input_files".into(),
                input_kind: "browser".into(),
                secret_input: false,
                authorization_category: "external_effect".into(),
                browser_origin: Some("https://example.test".into()),
            }],
            allowed_browser_origins: vec!["https://example.test".into()],
            browser_scope: None,
            recording_output_dir: None,
            recording_audio_grant: None,
            capture_preparation: None,
            expires_at_unix_ms: expires,
        })
        .unwrap();

    // Read-only cdp_ax_snapshot is allowed without browser input.
    let mut read_only_state = ResidentBrowserExtensionState::new(
        authority.as_ref(),
        "conn-cdp-ro",
        &receipt.authorization_id,
        "session-cdp-ro".into(),
        "grant-cdp-1".into(),
        "CDP Enhanced Test",
        receipt.window_capability.clone(),
        5151,
        8888,
        false,
        vec!["https://example.test".into()],
    )
    .await
    .unwrap();
    read_only_state
        .authorize_remote_call(
            authority.as_ref(),
            "provider-1",
            "https://example.test",
            "cdp_ax_snapshot",
            &json!({"max_nodes": 64}),
        )
        .await
        .unwrap();
    let denied = read_only_state
        .authorize_remote_call(
            authority.as_ref(),
            "provider-1",
            "https://example.test",
            "cdp_set_focus_emulation",
            &json!({"enabled": true}),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        denied,
        HostError::CodedProtocol {
            code: HostProtocolErrorCode::BrowserInputNotGranted,
            ..
        }
    ));

    // Mutating CDP commands succeed when browser input + file-upload scope are granted.
    let write_receipt = issuer
        .register(TrustedTaskAuthorizationRegistration {
            connection_id: None,
            task_id: None,
            task_grant_id: "grant-cdp-2".into(),
            application_label: "CDP Enhanced Write Test".into(),
            target: TrustedTaskAuthorizationTarget::ExactWindow {
                process_id: 5152,
                window_handle: 8889,
            },
            allowed_host_methods: vec!["browser_extension_call".into()],
            allowed_actions: vec![TrustedTaskActionScope {
                action: "browser_extension_set_input_files".into(),
                input_kind: "browser".into(),
                secret_input: false,
                authorization_category: "external_effect".into(),
                browser_origin: Some("https://example.test".into()),
            }],
            allowed_browser_origins: vec!["https://example.test".into()],
            browser_scope: None,
            recording_output_dir: None,
            recording_audio_grant: None,
            capture_preparation: None,
            expires_at_unix_ms: expires,
        })
        .unwrap();
    let mut write_state = ResidentBrowserExtensionState::new(
        authority.as_ref(),
        "conn-cdp-rw",
        &write_receipt.authorization_id,
        "session-cdp-rw".into(),
        "grant-cdp-2".into(),
        "CDP Enhanced Write Test",
        write_receipt.window_capability.clone(),
        5152,
        8889,
        true,
        vec!["https://example.test".into()],
    )
    .await
    .unwrap();
    write_state
        .authorize_remote_call(
            authority.as_ref(),
            "provider-1",
            "https://example.test",
            "cdp_set_focus_emulation",
            &json!({"enabled": true}),
        )
        .await
        .unwrap();
    write_state
        .authorize_remote_call(
            authority.as_ref(),
            "provider-1",
            "https://example.test",
            "cdp_set_file_input_files",
            &json!({"files": ["/tmp/asset.png"], "backend_node_id": 42}),
        )
        .await
        .unwrap();

    // Out-of-bounds max_nodes fails closed before forwarding.
    assert!(
        write_state
            .authorize_remote_call(
                authority.as_ref(),
                "provider-1",
                "https://example.test",
                "cdp_ax_snapshot",
                &json!({"max_nodes": 1024}),
            )
            .await
            .is_err()
    );
}

#[rstest]
#[tokio::test]
async fn focus_emulation_rejects_revoked_lease_without_dispatch() {
    use crate::{
        ResidentBrowserExtensionState, TrustedTaskAuthorizationRegistration,
        TrustedTaskAuthorizationTarget, trusted_task_authorization_broker,
    };

    let registry = crate::browser_extension::browser_extension_registry();
    let registered = registry
        .register_with_window(
            &cdp_hello(true),
            "chrome-extension://published-extension/",
            5153,
            Some(8890),
            None,
        )
        .await
        .unwrap();
    let provider_id = registered["provider_id"].as_str().unwrap().to_owned();
    let provider_secret = registered["provider_secret"].as_str().unwrap().to_owned();

    let (issuer, authority) = trusted_task_authorization_broker();
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 60_000;
    let receipt = issuer
        .register(TrustedTaskAuthorizationRegistration {
            connection_id: None,
            task_id: None,
            task_grant_id: "grant-cdp-revoke".into(),
            application_label: "CDP Revoke Test".into(),
            target: TrustedTaskAuthorizationTarget::ExactWindow {
                process_id: 5153,
                window_handle: 8890,
            },
            allowed_host_methods: vec!["browser_extension_call".into()],
            allowed_actions: vec![],
            allowed_browser_origins: vec!["https://example.test".into()],
            browser_scope: None,
            recording_output_dir: None,
            recording_audio_grant: None,
            capture_preparation: None,
            expires_at_unix_ms: expires,
        })
        .unwrap();

    let mut state = ResidentBrowserExtensionState::new(
        authority.as_ref(),
        "conn-cdp-revoke",
        &receipt.authorization_id,
        "session-cdp-revoke".into(),
        "grant-cdp-revoke".into(),
        "CDP Revoke Test",
        receipt.window_capability.clone(),
        5153,
        8890,
        true,
        vec!["https://example.test".into()],
    )
    .await
    .unwrap();

    issuer.revoke(&receipt.authorization_id).unwrap();

    let remote_err = state
        .authorize_remote_call(
            authority.as_ref(),
            &provider_id,
            "https://example.test",
            "cdp_set_focus_emulation",
            &json!({"enabled": true}),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        remote_err,
        HostError::CodedProtocol {
            code: HostProtocolErrorCode::TaskAuthorizationRevoked,
            ..
        }
    ));

    let call_err = state
        .call(
            authority.as_ref(),
            true,
            &provider_id,
            "https://example.test",
            "cdp_set_focus_emulation",
            &json!({"enabled": true}),
            1_000,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        call_err,
        HostError::CodedProtocol {
            code: HostProtocolErrorCode::TaskAuthorizationRevoked,
            ..
        }
    ));

    // Confirm no command was queued for the provider.
    let polled = registry
        .next_command(&provider_id, &provider_secret, 100)
        .await
        .unwrap();
    assert!(polled["command"].is_null(), "unexpected dispatch: {polled}");

    let _ = registry.unregister(&provider_id, &provider_secret).await;
}
