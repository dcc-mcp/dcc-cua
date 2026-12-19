use super::*;
use rstest::rstest;

struct AllowingConfirmationHost;
struct DenyingConfirmationHost;

#[async_trait::async_trait]
impl crate::TrustedActionConfirmationHost for AllowingConfirmationHost {
    async fn confirm(
        &self,
        request: crate::TrustedActionConfirmationRequest,
    ) -> Result<crate::TrustedActionConfirmationDecision, crate::TrustedActionConfirmationHostError>
    {
        Ok(crate::TrustedActionConfirmationDecision {
            action: crate::TrustedActionConfirmationAction::Allow,
            request_digest: request.request_digest,
        })
    }
}

#[async_trait::async_trait]
impl crate::TrustedActionConfirmationHost for DenyingConfirmationHost {
    async fn confirm(
        &self,
        request: crate::TrustedActionConfirmationRequest,
    ) -> Result<crate::TrustedActionConfirmationDecision, crate::TrustedActionConfirmationHostError>
    {
        Ok(crate::TrustedActionConfirmationDecision {
            action: crate::TrustedActionConfirmationAction::Deny,
            request_digest: request.request_digest,
        })
    }
}

#[rstest]
#[case("browser_activate_tab")]
#[case("browser_extension_close_tab")]
#[tokio::test]
async fn tab_control_without_a_lease_requires_trusted_confirmation(#[case] action: &str) {
    let (_, authority) = crate::trusted_task_authorization_broker();
    let empty = crate::HostSecurityServices::default();
    let authorized = empty.clone().with_task_authorization_host(authority);
    let confirmed = empty
        .clone()
        .with_confirmation_host(std::sync::Arc::new(AllowingConfirmationHost));
    let denied_confirmation = empty
        .clone()
        .with_confirmation_host(std::sync::Arc::new(DenyingConfirmationHost));
    let authorized_and_confirmed = authorized
        .clone()
        .with_confirmation_host(std::sync::Arc::new(AllowingConfirmationHost));
    for (services, allow_trusted_confirmation, allowed) in [
        (&empty, true, false),
        (&authorized, true, false),
        (&confirmed, false, false),
        (&confirmed, true, true),
        (&denied_confirmation, true, false),
        (&authorized_and_confirmed, true, false),
    ] {
        let result = authorize_tab_control_scope(
            services.task_authorization_host.as_deref(),
            services.confirmation_host.as_deref(),
            allow_trusted_confirmation,
            None,
            "session",
            "grant",
            "window",
            42,
            77,
            "https://example.com",
            action,
        )
        .await;
        if allowed {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(HostError::CodedProtocol {
                    code: HostProtocolErrorCode::TaskAuthorizationDenied,
                    ..
                })
            ));
        }
    }
}

#[rstest]
#[case("browser_activate_tab")]
#[case("browser_extension_close_tab")]
#[tokio::test]
async fn tab_control_confirmation_respects_exact_origin_policy(#[case] action: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.json");
    for decision in ["allow", "deny", "ask"] {
        std::fs::write(
            &path,
            json!({
                "schema": "dcc-cua.policy.v1",
                "enforcement": "enforce",
                "default_decision": "deny",
                "rules": [{
                    "id": "tab-control",
                    "match": {
                        "origin": "https://example.com",
                        "categories": ["external_effect"],
                        "actions": [action]
                    },
                    "decision": decision
                }]
            })
            .to_string(),
        )
        .unwrap();
        let host = crate::PolicyBackedConfirmationHost::from_policy_file_strict(&path, None);
        for (origin, confirmation_enabled, allowed) in [
            ("https://example.com", true, decision == "allow"),
            ("https://example.com", false, false),
            ("https://other.test", true, false),
        ] {
            let result = authorize_tab_control_scope(
                None,
                Some(&host),
                confirmation_enabled,
                None,
                "session",
                "grant",
                "window",
                42,
                77,
                origin,
                action,
            )
            .await;
            assert_eq!(result.is_ok(), allowed, "{decision}: {origin}");
        }
    }
}

async fn register_test_provider(registry: &BrowserExtensionRegistry) -> (String, String) {
    let hello = json!({
        "schema": "dcc-cua.browser-extension.v1",
        "type": "hello",
        "protocol": { "min": 1, "max": 1 },
        "extension": { "id": "test-extension", "version": "0.6.0" },
        "capabilities": [CAPABILITY],
        "pairing": {
            "session_nonce": "nonce",
            "tab_id": 7,
            "window_id": 9,
            "origin": "https://example.com",
            "document_id": "doc"
        }
    });
    let registered = registry
        .register_with_window(
            &hello,
            "chrome-extension://test-extension/",
            42,
            Some(77),
            Some("task"),
        )
        .await
        .unwrap();
    (
        registered["provider_id"].as_str().unwrap().to_owned(),
        registered["provider_secret"].as_str().unwrap().to_owned(),
    )
}

#[rstest]
#[tokio::test]
async fn open_tab_round_trip_validates_window_claim_and_activation() {
    let registry = BrowserExtensionRegistry::new();
    let (provider, secret) = register_test_provider(&registry).await;
    let command = TaskOpenTabCommand::parse(
        "claim_tab",
        &json!({
            "tab_id": 12,
            "title": "CI Jobs",
            "url": "https://ci.example.test/jobs"
        }),
    )
    .unwrap();
    command
        .require_origin(|origin| origin == "https://ci.example.test")
        .unwrap();

    let bridge = async {
        let next = registry
            .next_command(&provider, &secret, 1000)
            .await
            .unwrap()["command"]
            .clone();
        assert_eq!(next["method"], "claim_tab");
        assert_eq!(next["tab_id"], 7);
        assert_eq!(next["target_tab_id"], 12);
        assert_eq!(next["title"], "CI Jobs");
        assert_eq!(next["url"], "https://ci.example.test/jobs");

        registry
            .complete(
                &provider,
                &secret,
                json!({
                    "schema": "dcc-cua.browser-extension.v1",
                    "type": "response",
                    "request_id": next["request_id"],
                    "ok": true,
                    "result": {
                        "claimed": true,
                        "tab_id": 12,
                        "window_id": 9,
                        "title": "CI Jobs",
                        "url": "https://ci.example.test/jobs",
                        "active": false,
                        "group_id": null
                    }
                }),
            )
            .await
            .unwrap();
    };

    let (response, ()) = tokio::join!(
        registry.execute_task_open_tab_command(
            &provider,
            42,
            77,
            "https://example.com",
            "task",
            "claim_tab",
            &command,
            1000
        ),
        bridge,
    );
    let value = response.unwrap();
    assert_eq!(value["method"], "claim_tab");
    assert_eq!(value["result"]["claimed"], true);
    assert_eq!(value["result"]["tab_id"], 12);
}

#[rstest]
fn claim_tab_and_activate_tab_reject_bad_origins_and_parameters() {
    let claim = TaskOpenTabCommand::parse(
        "claim_tab",
        &json!({
            "tab_id": 15,
            "title": "Admin",
            "url": "https://other.example.test/admin"
        }),
    )
    .unwrap();
    assert!(
        claim
            .require_origin(|origin| origin == "https://example.com")
            .is_err()
    );
    assert!(
        TaskOpenTabCommand::parse(
            "claim_tab",
            &json!({"tab_id": 15, "title": "Bad", "url": "file:///etc/passwd"})
        )
        .is_err()
    );
    assert!(TaskOpenTabCommand::parse("list_open_tabs", &json!({"extra": 1})).is_err());
    assert!(TaskOpenTabCommand::parse("activate_tab", &json!({"tab_id": 0})).is_err());
    let activate = TaskOpenTabCommand::parse("activate_tab", &json!({"tab_id": 15})).unwrap();
    assert!(activate.requires_browser_input());
}

#[rstest]
#[case("browser_activate_tab")]
#[case("browser_extension_close_tab")]
#[tokio::test]
async fn tab_control_requires_its_exact_origin_action_scope(#[case] action: &str) {
    use crate::action_confirmation::ConfirmationWindowIdentity;
    use crate::task_authorization::{TaskAuthorizationBinding, issue_task_authorization};
    use crate::{
        TrustedTaskActionScope, TrustedTaskAuthorizationRegistration,
        TrustedTaskAuthorizationTarget, trusted_task_authorization_broker,
    };

    let (issuer, authority) = trusted_task_authorization_broker();
    let expires = crate::session_events::observed_at_millis() + 60_000;

    // Empty allowed_actions (even if allow_browser_input is true) must deny activate_tab.
    let empty_receipt = issuer
        .register(TrustedTaskAuthorizationRegistration {
            connection_id: None,
            task_id: None,
            task_grant_id: "grant-empty".into(),
            application_label: "Browser".into(),
            target: TrustedTaskAuthorizationTarget::ExactWindow {
                process_id: 42,
                window_handle: 77,
            },
            allowed_host_methods: vec!["browser_extension_call".into()],
            allowed_actions: vec![],
            allowed_browser_origins: vec!["https://example.com".into()],
            browser_scope: None,
            recording_output_dir: None,
            recording_audio_grant: None,
            capture_preparation: None,
            expires_at_unix_ms: expires,
        })
        .unwrap();
    let empty_lease = issue_task_authorization(
        Some(authority.as_ref()),
        TaskAuthorizationBinding::window(
            "conn-1",
            &empty_receipt.authorization_id,
            "sess-1",
            "grant-empty",
            "Browser",
            &empty_receipt.window_capability,
            ConfirmationWindowIdentity {
                process_id: 42,
                window_handle: 77,
            },
        ),
    )
    .await
    .unwrap();
    let denied = authorize_tab_control_scope(
        Some(authority.as_ref()),
        None,
        false,
        Some(&empty_lease),
        "sess-1",
        "grant-empty",
        &empty_receipt.window_capability,
        42,
        77,
        "https://example.com",
        action,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        denied,
        HostError::CodedProtocol {
            code: HostProtocolErrorCode::TaskAuthorizationDenied,
            ..
        }
    ));

    // Exact-origin browser_activate_tab scope succeeds for that origin and denies others.
    let granted_receipt = issuer
        .register(TrustedTaskAuthorizationRegistration {
            connection_id: None,
            task_id: None,
            task_grant_id: "grant-ok".into(),
            application_label: "Browser".into(),
            target: TrustedTaskAuthorizationTarget::ExactWindow {
                process_id: 42,
                window_handle: 77,
            },
            allowed_host_methods: vec!["browser_extension_call".into()],
            allowed_actions: vec![TrustedTaskActionScope {
                action: action.into(),
                input_kind: "browser".into(),
                secret_input: false,
                authorization_category: "external_effect".into(),
                browser_origin: Some("https://example.com".into()),
            }],
            allowed_browser_origins: vec!["https://example.com".into()],
            browser_scope: None,
            recording_output_dir: None,
            recording_audio_grant: None,
            capture_preparation: None,
            expires_at_unix_ms: expires,
        })
        .unwrap();
    let granted_lease = issue_task_authorization(
        Some(authority.as_ref()),
        TaskAuthorizationBinding::window(
            "conn-2",
            &granted_receipt.authorization_id,
            "sess-2",
            "grant-ok",
            "Browser",
            &granted_receipt.window_capability,
            ConfirmationWindowIdentity {
                process_id: 42,
                window_handle: 77,
            },
        ),
    )
    .await
    .unwrap();
    authorize_tab_control_scope(
        Some(authority.as_ref()),
        None,
        false,
        Some(&granted_lease),
        "sess-2",
        "grant-ok",
        &granted_receipt.window_capability,
        42,
        77,
        "https://example.com",
        action,
    )
    .await
    .unwrap();
    assert!(
        authorize_tab_control_scope(
            None,
            None,
            false,
            Some(&granted_lease),
            "sess-2",
            "grant-ok",
            &granted_receipt.window_capability,
            42,
            77,
            "https://example.com",
            action,
        )
        .await
        .is_err(),
        "a lease without its authorization host must fail closed"
    );
    let other_action = if action == "browser_activate_tab" {
        "browser_extension_close_tab"
    } else {
        "browser_activate_tab"
    };
    assert!(
        authorize_tab_control_scope(
            Some(authority.as_ref()),
            None,
            false,
            Some(&granted_lease),
            "sess-2",
            "grant-ok",
            &granted_receipt.window_capability,
            42,
            77,
            "https://example.com",
            other_action
        )
        .await
        .is_err()
    );
    assert!(
        authorize_tab_control_scope(
            Some(authority.as_ref()),
            None,
            false,
            Some(&granted_lease),
            "sess-2",
            "grant-ok",
            &granted_receipt.window_capability,
            42,
            77,
            "https://other.test",
            action,
        )
        .await
        .is_err()
    );
    issuer.revoke(&granted_receipt.authorization_id).unwrap();
    assert!(
        authorize_tab_control_scope(
            Some(authority.as_ref()),
            None,
            false,
            Some(&granted_lease),
            "sess-2",
            "grant-ok",
            &granted_receipt.window_capability,
            42,
            77,
            "https://example.com",
            action,
        )
        .await
        .is_err(),
        "revoked leases must not authorize tab control"
    );
}

#[rstest]
fn close_tab_parser_and_projection_are_fail_closed_and_redacted() {
    let close = TaskOpenTabCommand::parse("close_tab", &json!({"tab_id": 12})).unwrap();
    assert!(close.requires_browser_input());
    assert_eq!(close.authorization_action(), "browser_extension_close_tab");
    let (method, params) = close.wire_request();
    assert_eq!(method, "close_tab");
    assert_eq!(params, json!({"target_tab_id": 12}));
    for invalid in [
        json!({}),
        json!({"tab_id": 0}),
        json!({"tab_id": -1}),
        json!({"tab_id": 12, "task_scope": "forged"}),
        json!({"tab_id": 12, "opened_by": "task"}),
    ] {
        assert!(TaskOpenTabCommand::parse("close_tab", &invalid).is_err());
    }
    let receipt = close
        .project(
            &json!({"closed": 0, "kept": 1, "refused": 1,
        "reason": "tab_not_owned", "url": "private", "task_scope": "private"}),
            9,
        )
        .unwrap();
    assert!(receipt.get("url").is_none());
    assert!(receipt.get("task_scope").is_none());
    assert!(
        close
            .project(
                &json!({"closed": 1, "kept": 0, "refused": 0,
        "reason": "tab_not_owned"}),
                9
            )
            .is_err()
    );
    assert!(
        close
            .project(
                &json!({"closed": 0, "kept": 1, "refused": 1,
        "reason": "unexpected"}),
                9
            )
            .is_err()
    );
}

#[rstest]
fn listing_preserves_known_origin_and_defaults_legacy_origins_to_unknown() {
    let listing = TaskOpenTabCommand::List;
    let raw = json!({"window_id": 9, "truncated": false, "tabs": [
        {"tab_id": 12, "window_id": 9, "title": "Page", "url": "https://example.com/",
            "active": false, "group_id": null, "opened_by": "task"},
        {"tab_id": 13, "window_id": 9, "title": "User", "url": "https://example.com/",
            "active": true, "group_id": null}
    ]});
    let result = listing.project(&raw, 9).unwrap();
    assert_eq!(result["tabs"][0]["opened_by"], "task");
    assert_eq!(result["tabs"][1]["opened_by"], "user_or_unknown");
    let mut invalid = raw;
    invalid["tabs"][0]["opened_by"] = json!("forged");
    assert!(listing.project(&invalid, 9).is_err());
}

#[rstest]
#[tokio::test]
async fn close_requires_the_new_extension_capability_before_dispatch() {
    let registry = BrowserExtensionRegistry::new();
    let (provider, _secret) = register_test_provider(&registry).await;
    let command = TaskOpenTabCommand::parse("close_tab", &json!({"tab_id": 12})).unwrap();
    assert!(
        registry
            .execute_task_open_tab_command(
                &provider,
                42,
                77,
                "https://example.com",
                "task",
                "close_tab",
                &command,
                1000
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("cleanup unsupported")
    );
}
