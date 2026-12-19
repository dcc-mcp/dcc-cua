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
        use dcc_cua_core::ComputerUseNativeToolRouteEntrypoint;
        let diagnostic = dcc_cua_core::native_tool_route(name);
        let entrypoint = match diagnostic
            .as_ref()
            .map(|route| route.recommended_entrypoint)
        {
            None | Some(ComputerUseNativeToolRouteEntrypoint::CallGlobalTool) => "call --tool",
            Some(ComputerUseNativeToolRouteEntrypoint::LaunchSubcommand) => "launch",
            Some(ComputerUseNativeToolRouteEntrypoint::McpServerStartTask) => {
                "mcp-server start_task + dcc_cua_task_call"
            }
            Some(ComputerUseNativeToolRouteEntrypoint::McpServerStartTaskOrHostSession) => {
                "mcp-server start_task + dcc_cua_task_call or authorized Host session"
            }
        };
        let route = serde_json::json!({
            "unscoped_call": diagnostic.is_none(),
            "recommended_entrypoint": entrypoint,
        });
        if let Some(object) = tool.as_object_mut() {
            object.insert("cli_route".into(), route);
        }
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

#[cfg(test)]
mod tests;
