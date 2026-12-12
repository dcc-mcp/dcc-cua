use super::*;
use rstest::rstest;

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
