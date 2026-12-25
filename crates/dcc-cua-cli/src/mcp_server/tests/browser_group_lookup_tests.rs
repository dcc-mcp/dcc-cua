use super::*;
use rstest::rstest;

#[rstest]
#[case(Framing::Mcp)]
#[case(Framing::Terminal)]
fn group_lookup_uses_the_same_scoped_method_in_both_stdio_entry_points(#[case] framing: Framing) {
    let tool_call = json!({"name":"dcc_cua_task_call","arguments":{
        "task_id":"browser-task","method":"browser_extension_call","params":{
            "provider_id":"paired","expected_origin":"https://ci.example.test",
            "method":"resolve_tab_in_group","params":{
                "group":"Orange CI","url_hint":"https://ci.example.test/runs/2"
            }
        }
    }});
    let request = match framing {
        Framing::Mcp => json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":tool_call}),
        Framing::Terminal => {
            let mut call = tool_call;
            call["id"] = json!(1);
            call
        }
    };
    let decoded = framing.decode(request).unwrap();
    let args = &decoded["params"]["arguments"];
    let method = args["method"].as_str().unwrap();
    assert!(method_allowed(TaskSurface::Browser, method));
    assert!(!method_allowed(TaskSurface::Window, method));
    assert!(validate_task_method_params(method, &args["params"]).is_ok());
    let mut invalid = args["params"].clone();
    invalid["params"]["create_if_missing"] = json!(true);
    assert!(validate_task_method_params(method, &invalid).is_err());
    assert!(
        validate_task_method_params(
            "browser_extension_pair",
            &json!({
                "expected_origin":"https://ci.example.test","expected_tab_id":8
            })
        )
        .is_ok()
    );
}

#[rstest]
#[case(Framing::Mcp)]
#[case(Framing::Terminal)]
fn open_tab_control_validates_in_both_stdio_entry_points(#[case] framing: Framing) {
    for (method, params, valid) in [
        ("list_open_tabs", json!({}), true),
        ("list_open_tabs", json!({"extra": 1}), false),
        (
            "claim_tab",
            json!({"tab_id": 12, "title": "CI Jobs", "url": "https://ci.example.test/jobs"}),
            true,
        ),
        (
            "claim_tab",
            json!({"tab_id": 12, "title": "Bad", "url": "file:///etc/passwd"}),
            false,
        ),
        ("activate_tab", json!({"tab_id": 12}), true),
        ("activate_tab", json!({"tab_id": 0}), false),
        ("close_tab", json!({"tab_id": 12}), true),
        ("close_tab", json!({"tab_id": 0}), false),
        (
            "close_tab",
            json!({"tab_id": 12, "task_scope": "forged"}),
            false,
        ),
    ] {
        let tool_call = json!({"name":"dcc_cua_task_call","arguments":{
            "task_id":"browser-task","method":"browser_extension_call","params":{
                "provider_id":"paired","expected_origin":"https://ci.example.test",
                "method":method,"params":params
            }
        }});
        let request = match framing {
            Framing::Mcp => {
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":tool_call})
            }
            Framing::Terminal => {
                let mut call = tool_call;
                call["id"] = json!(1);
                call
            }
        };
        let decoded = framing.decode(request).unwrap();
        let args = &decoded["params"]["arguments"];
        assert_eq!(
            validate_task_method_params(args["method"].as_str().unwrap(), &args["params"]).is_ok(),
            valid
        );
    }
}
