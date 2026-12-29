use super::{execute, parse};
use rstest::rstest;
use serde_json::{Value, json};

struct Fixture {
    first: Option<bool>,
    last: bool,
    clicked: bool,
    document: Option<(String, String)>,
}

impl execute::Transport for Fixture {
    async fn send(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        let context = json!({
            "status": "started", "task_id": "sample", "provider": "dcc-cua",
            "runtime_version": env!("CARGO_PKG_VERSION"),
            "target": {"process_id": 71, "window_handle": 403},
        });
        let body = match (tool, args["method"].as_str()) {
            ("start_task", _) => context,
            ("prepare_workspace", _) => json!({"ok":true,"actions":[]}),
            ("dcc_cua_task_call", Some("accessibility_snapshot")) => {
                let state = if self.clicked { "After" } else { "Before" };
                let mut root = json!({
                    "backend":"windows_uia","accessibility_available":true,
                    "projection":"control_names","full_node_count":6,"node_count":2,
                    "elements":[
                        {"name":"Next","role":"Button","offscreen":false,"enabled":true,
                         "policy_tier":"task_grant","backend":"windows_uia",
                         "element_index":1,"element_token":"sample-token"},
                        {"name":state,"role":"Text","offscreen":false}
                    ]
                });
                if let Some((before, after)) = &self.document {
                    root["document_url"] = json!("https://example.test/page");
                    root["document_url_sha256"] = json!(if self.clicked { after } else { before });
                }
                let truncated = if self.clicked {
                    Some(self.last)
                } else {
                    self.first
                };
                if let Some(cut) = truncated {
                    root["truncated"] = json!(cut);
                }
                json!({"task_context":context,"type":"accessibility_snapshot",
                       "root":root,"observation_id":state,"accessibility_state_id":state})
            }
            ("dcc_cua_task_call", Some("execute_action")) => {
                assert!(!self.clicked, "an uncertain action must not be replayed");
                self.clicked = true;
                json!({"task_context":context,"success":true})
            }
            _ => panic!("unexpected call"),
        };
        Ok(json!({"structuredContent":body}))
    }
}

#[rstest]
#[case::legacy_host(None, false, 0, false)]
#[case::partial_before(Some(true), false, 0, false)]
#[case::partial_after(Some(false), true, 1, false)]
#[case::complete(Some(false), false, 1, true)]
#[tokio::test]
async fn incomplete_trees_neither_authorize_a_click_nor_confirm_its_effect(
    #[case] first: Option<bool>,
    #[case] last: bool,
    #[case] actions: usize,
    #[case] confirmed: bool,
) {
    let button = json!({"name":"Next","role":"Button"});
    let plan = parse(
        &json!({
            "version":2,"target":{"process_id":71,"window_handle":403,
                "application_label":"Fixture","runtime":env!("CARGO_PKG_VERSION")},
            "max_nodes":20,"max_depth":3,"anchor":button,
            "steps":[{"control":button,"before":[{"name":"Before","role":"Text"}],
                      "after":[{"name":"After","role":"Text"}]}]
        })
        .to_string(),
    )
    .unwrap();
    let mut fixture = Fixture {
        first,
        last,
        clicked: false,
        document: None,
    };
    let outcome = execute::drive(&plan, &mut fixture).await;
    assert_eq!(outcome["ok"], confirmed);
    assert_eq!(outcome["actions_requested"], actions);
    assert_eq!(outcome["unconfirmed_action"], actions == 1 && !confirmed);
    if !confirmed {
        assert_eq!(outcome["reason"], "incomplete_observation");
    }
}

#[rstest]
fn document_binding_distinguishes_redacted_navigation() {
    use sha2::{Digest, Sha256};
    let full = "https://example.test/page?q=one#left";
    let public = "https://example.test/page";
    let digest = json!(format!("{:x}", Sha256::digest(full.as_bytes())));
    assert!(execute::verify_document_url(Some(full), None, Some(public), Some(&digest)).is_ok());
    for changed in [
        public,
        "https://example.test/page?q=two#left",
        "https://example.test/page?q=one#right",
    ] {
        assert_eq!(
            execute::verify_document_url(Some(changed), None, Some(public), Some(&digest)),
            Err("document_changed")
        );
    }
    assert_eq!(
        execute::verify_document_url(Some(full), None, None, Some(&digest)),
        Err("missing_document")
    );
    assert_eq!(
        execute::verify_document_url(Some(public), None, Some(public), Some(&json!(true))),
        Err("document_changed")
    );
    assert!(execute::verify_document_url(Some(full), None, Some(full), None).is_ok());
}

fn pinned_recipe() -> Value {
    let button = json!({"name":"Next","role":"Button"});
    json!({
        "version":2,"target":{"process_id":71,"window_handle":403,
            "application_label":"Fixture","runtime":env!("CARGO_PKG_VERSION"),
            "document_url":"https://example.test/page","document_url_sha256":"a".repeat(64)},
        "max_nodes":20,"max_depth":3,"anchor":button,
        "steps":[{"control":button,"before":[{"name":"Before","role":"Text"}],
                  "after":[{"name":"After","role":"Text"}]}]
    })
}

#[rstest]
#[case("a", "a", true, 1)]
#[case("b", "b", false, 0)]
#[case("a", "b", false, 1)]
#[tokio::test]
async fn redacted_document_plans_check_identity_before_and_after_click(
    #[case] before: &str,
    #[case] after: &str,
    #[case] confirmed: bool,
    #[case] actions: u64,
) {
    let plan = parse(&pinned_recipe().to_string()).unwrap();
    let mut fixture = Fixture {
        first: Some(false),
        last: false,
        clicked: false,
        document: Some((before.repeat(64), after.repeat(64))),
    };
    let result = execute::drive(&plan, &mut fixture).await;
    assert_eq!(result["ok"], confirmed, "{result}");
    assert_eq!(result["actions_requested"], actions);
    assert_eq!(result["unconfirmed_action"], actions == 1 && !confirmed);
    if !confirmed {
        assert_eq!(result["reason"], "document_changed");
    }
    assert!(
        execute::verify_document_url(
            Some("https://example.test/page"),
            Some(&"a".repeat(64)),
            Some("https://example.test/page"),
            None
        )
        .is_err()
    );
}

#[rstest]
fn document_digest_requires_an_exact_url_and_separates_saved_plans() {
    let mut recipe = pinned_recipe();
    let first = parse(&recipe.to_string()).unwrap().fingerprint().unwrap();
    recipe["target"]["document_url_sha256"] = json!("b".repeat(64));
    let second = parse(&recipe.to_string()).unwrap().fingerprint().unwrap();
    assert_ne!(first, second);
    for invalid in ["", "abc", &"z".repeat(64)] {
        recipe["target"]["document_url_sha256"] = json!(invalid);
        assert!(parse(&recipe.to_string()).is_err());
    }
    recipe["target"]["document_url_sha256"] = json!("a".repeat(64));
    recipe["target"]["document_url"] = Value::Null;
    assert!(parse(&recipe.to_string()).is_err());
}
