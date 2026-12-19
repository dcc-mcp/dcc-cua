use super::annotate_cli_routes;
use rstest::rstest;
use serde_json::json;

#[rstest]
fn tool_inventory_describes_unscoped_compatibility() {
    let mut inventory = json!({"tools": [
        {"name": "browser_prepare"},
        {"name": "launch_app"},
        {"name": "health_report"}
    ]});
    annotate_cli_routes(&mut inventory);
    assert_eq!(inventory["tools"][0]["cli_route"]["unscoped_call"], false);
    assert_eq!(
        inventory["tools"][0]["cli_route"]["recommended_entrypoint"],
        "mcp-server start_task + dcc_cua_task_call"
    );
    assert_eq!(
        inventory["tools"][1]["cli_route"]["recommended_entrypoint"],
        "launch"
    );
    assert_eq!(inventory["tools"][2]["cli_route"]["unscoped_call"], true);
    let mut restricted = json!({"tools": [{"name": "start_session"}]});
    annotate_cli_routes(&mut restricted);
    assert_eq!(restricted["tools"][0]["cli_route"]["unscoped_call"], false);
}
