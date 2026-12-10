use super::*;
use rstest::rstest;

#[rstest]
#[case("https://example.com/target", 9, true)]
#[case("https://example.com/other", 9, false)]
#[case("https://example.com/target", 10, false)]
#[tokio::test]
async fn paired_window_group_resolution_checks_live_url_and_pairing(
    #[case] returned_url: &str,
    #[case] returned_window: u64,
    #[case] valid: bool,
) {
    let registry = BrowserExtensionRegistry::new();
    let hello = json!({
        "schema":"dcc-cua.browser-extension.v1","type":"hello",
        "protocol":{"min":1,"max":1},
        "extension":{"id":"test-extension","version":"1.0.0"},
        "capabilities":[CAPABILITY],
        "pairing":{"session_nonce":"nonce","tab_id":7,"window_id":9,
            "origin":"https://example.com","document_id":"doc"}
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
    let provider = registered["provider_id"].as_str().unwrap();
    let secret = registered["provider_secret"].as_str().unwrap();
    let lookup = TaskTabGroupLookup::parse(
        "resolve_tab_in_group",
        &json!({
            "group": "Orange CI", "url_hint": "https://example.com/target"
        }),
    )
    .unwrap();
    let bridge = async {
        let command =
            registry.next_command(provider, secret, 1000).await.unwrap()["command"].clone();
        assert_eq!(command["method"], "resolve_existing_task_tab");
        assert_eq!(command["tab_id"], 7);
        assert_eq!(command["group"], "Orange CI");
        assert_eq!(command["url_hint"], "https://example.com/target");
        assert!(command.get("create_if_missing").is_none());

        registry.complete(provider, secret, json!({
            "schema":"dcc-cua.browser-extension.v1","type":"response",
            "request_id":command["request_id"],"ok":true,
            "result":{"track":"native","window_id":returned_window,"tab_id":8,
                "url":returned_url,"title":"Target","requires_explicit_pairing":false,
                "metadata_unavailable":false,"group":{"group_key":"orange-ci","title":"Orange CI",
                "color":"orange","collapsed":false,"tab_count":2}}
        })).await.unwrap();
    };
    let (response, ()) = tokio::join!(
        registry.lookup_task_tab_group(
            provider,
            42,
            77,
            "https://example.com",
            "task",
            "resolve_tab_in_group",
            &lookup,
            1000
        ),
        bridge,
    );
    if valid {
        let value = response.unwrap();
        assert_eq!(value["method"], "resolve_tab_in_group");
        assert_eq!(value["result"]["tab_id"], 8);
        assert_eq!(value["result"]["requires_explicit_pairing"], true);
    } else {
        assert!(
            response
                .unwrap_err()
                .to_string()
                .contains("invalid paired-window")
        );
    }
}

#[rstest]
fn group_lookup_refuses_ungranted_urls_and_creation_options() {
    let lookup = TaskTabGroupLookup::parse(
        "resolve_tab_in_group",
        &json!({
            "group": "Orange CI", "url_hint": "https://example.com/target"
        }),
    )
    .unwrap();
    assert!(
        lookup
            .require_origin(|origin| origin == "https://other.example")
            .is_err()
    );
    assert!(
        lookup
            .require_origin(|origin| origin == "https://example.com")
            .is_ok()
    );
    assert!(TaskTabGroupLookup::parse("resolve_tab_in_group", &json!({
        "group": "Orange CI", "url_hint": "https://example.com/target", "create_if_missing":true
    })).is_err());
}
