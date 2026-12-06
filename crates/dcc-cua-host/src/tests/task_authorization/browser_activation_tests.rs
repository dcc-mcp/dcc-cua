use super::*;
use rstest::rstest;

#[rstest]
fn browser_tab_activation_requires_an_exact_origin_action_scope() {
    let valid = json!({"action":"browser_activate_tab", "input_kind":"browser",
        "secret_input":false, "authorization_category":"external_effect",
        "browser_origin":"https://example.test"});
    let scope: TrustedTaskActionScope = serde_json::from_value(valid.clone()).unwrap();
    assert!(scope.validate());
    assert!(scope.allows_browser_tab_activation(Some("https://example.test")));
    assert!(!scope.allows_browser_tab_activation(Some("https://other.test")));
    assert!(!scope.allows_browser_tab_activation(None));
    for (key, value) in [
        ("browser_origin", Value::Null),
        ("browser_origin", json!("https://example.test/path")),
        ("secret_input", json!(true)),
        ("authorization_category", json!("credential")),
    ] {
        let mut invalid = valid.clone();
        invalid[key] = value;
        let scope: TrustedTaskActionScope = serde_json::from_value(invalid).unwrap();
        assert!(!scope.validate());
    }
    assert!(
        crate::task_authorization_scope::is_task_authorizable_host_method("browser_activate_tab")
    );
}
