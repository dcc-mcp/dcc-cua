use super::*;

pub(super) async fn list_apps(
    driver: &ComputerUseDriver,
) -> Result<(), Box<dyn std::error::Error>> {
    stdoutln!(
        "{}",
        serde_json::to_string_pretty(&driver.list_apps().await?)?
    );
    Ok(())
}

pub(super) async fn list_tools(
    driver: &ComputerUseDriver,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut inventory = driver.list_tools().await?;
    annotate_cli_routes(&mut inventory);
    stdoutln!("{}", serde_json::to_string_pretty(&inventory)?);
    Ok(())
}

fn annotate_cli_routes(inventory: &mut serde_json::Value) {
    let Some(tools) = inventory
        .get_mut("tools")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    for tool in tools {
        let Some(name) = tool.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let route = match name {
            "launch_app" => serde_json::json!({
                "one_shot_call": false,
                "recommended_entrypoint": "launch"
            }),
            "browser_prepare" | "get_browser_state" | "page" => serde_json::json!({
                "one_shot_call": false,
                "recommended_entrypoint": "mcp-server start_task + dcc_cua_task_call"
            }),
            "check_permissions"
            | "health_report"
            | "get_accessibility_tree"
            | "get_config"
            | "set_config"
            | "replay_trajectory"
            | "install_ffmpeg" => serde_json::json!({
                "one_shot_call": true,
                "recommended_entrypoint": "call --tool"
            }),
            _ => serde_json::json!({
                "one_shot_call": false,
                "recommended_entrypoint": "mcp-server start_task + dcc_cua_task_call"
            }),
        };
        if let Some(object) = tool.as_object_mut() {
            object.insert("cli_route".into(), route);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::annotate_cli_routes;
    use serde_json::json;

    #[test]
    fn tool_inventory_describes_one_shot_compatibility() {
        let mut inventory = json!({"tools": [
            {"name": "browser_prepare"},
            {"name": "launch_app"},
            {"name": "health_report"}
        ]});
        annotate_cli_routes(&mut inventory);
        assert_eq!(inventory["tools"][0]["cli_route"]["one_shot_call"], false);
        assert_eq!(
            inventory["tools"][0]["cli_route"]["recommended_entrypoint"],
            "mcp-server start_task + dcc_cua_task_call"
        );
        assert_eq!(
            inventory["tools"][1]["cli_route"]["recommended_entrypoint"],
            "launch"
        );
        assert_eq!(inventory["tools"][2]["cli_route"]["one_shot_call"], true);
        let mut restricted = json!({"tools": [{"name": "start_session"}]});
        annotate_cli_routes(&mut restricted);
        assert_eq!(restricted["tools"][0]["cli_route"]["one_shot_call"], false);
    }
}

pub(super) async fn call_tool(
    driver: &ComputerUseDriver,
    flags: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let name = flag_value(flags, "--tool").ok_or("call requires --tool NAME")?;
    let arguments = json_arguments(flags)?;
    let output = flag_value(flags, "--output");
    let has_target = ["--app", "--pid", "--window-id", "--title"]
        .into_iter()
        .any(|flag| flag_value(flags, flag).is_some());
    if has_target && let Some(action) = actions::action_from_tool_call(&name, &arguments)? {
        return actions::execute_tool_action(driver, flags, action).await;
    }
    let result = if has_target {
        let scope = select_scope(driver, flags).await?;
        let app = application_label(flags);
        let session_id =
            flag_value(flags, "--session").unwrap_or_else(|| "dcc-cua-call-cli".into());
        let mut session = driver.session(scope, app, session_id)?;
        session.start().await?;
        let result = session.call_tool(&name, arguments).await;
        let stop_result = session.stop().await;
        let result = result?;
        stop_result?;
        result
    } else {
        driver.call_global_tool(&name, arguments).await?
    };
    if let (Some(path), Some(image)) = (output.as_deref(), result.images.first()) {
        fs::write(path, &image.data)?;
    }
    let mut value = result.value;
    if let Some(path) = output {
        value["_dcc_cua_image_output"] = json!(path);
    }
    stdoutln!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
