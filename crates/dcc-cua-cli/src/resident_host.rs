//! Sandboxed Resident Host discovery, routing, and diagnostics guidance.

use crate::cli_args::{HostRouteConfig, HostRouteMode, flag_value};
use crate::{connect_host, snapshot_transport, write_stdout_line};
use dcc_cua_client::{HostClient, SnapshotTransport};
use dcc_cua_core::{ComputerUseDriver, ComputerUseWindowQuery};
use serde_json::{Value, json};

pub(crate) fn apply_dispatch_context(
    method: &str,
    params: &mut serde_json::Value,
) -> Result<(), String> {
    if method == "open_session"
        && let Some(grant) = params
            .get_mut("grant")
            .and_then(serde_json::Value::as_object_mut)
        && let Some(context) = dcc_cua_host::AgentContext::resolve(grant.get("agent_context"))?
    {
        grant.insert("agent_context".into(), json!(context));
    }
    Ok(())
}

pub(crate) fn parse_host_batch(
    value: serde_json::Value,
) -> Result<Vec<HostBatchRequest>, Box<dyn std::error::Error>> {
    let requests = value
        .as_array()
        .ok_or("host-batch JSON must be an array of {method, params} objects")?;
    requests
        .iter()
        .enumerate()
        .map(|(index, request)| {
            dcc_cua_protocol::RequestEnvelope::from_value(request)
                .map_err(|error| format!("host-batch request {index}: {error}").into())
        })
        .collect()
}

type HostBatchRequest = dcc_cua_protocol::RequestEnvelope;

pub(crate) fn desktop_context_non_interactive() -> bool {
    #[cfg(windows)]
    {
        let report = dcc_cua_core::context_only_diagnostics();
        let data = &report["checks"]["execution_context"]["data"];
        if data["thread_desktop"]["receives_input"] == false {
            return true;
        }
        data["thread_desktop"]["name"]
            .as_str()
            .is_some_and(|name| !name.eq_ignore_ascii_case("default"))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) async fn resolve_host_endpoint(route: &HostRouteConfig) -> Option<String> {
    match route.via {
        HostRouteMode::Local => None,
        HostRouteMode::Host => Some(
            route
                .endpoint
                .clone()
                .unwrap_or_else(HostClient::default_endpoint),
        ),
        HostRouteMode::Auto => {
            if let Some(endpoint) = route.endpoint.as_ref() {
                return Some(endpoint.clone());
            }
            if !desktop_context_non_interactive() {
                return None;
            }
            let endpoint = HostClient::default_endpoint();
            let probe = tokio::time::timeout(std::time::Duration::from_millis(1500), async {
                let mut client = HostClient::connect_with_transport(
                    &endpoint,
                    "dcc-cua-route-probe",
                    SnapshotTransport::BinaryFrame,
                )
                .await?;
                client.ping().await
            })
            .await;
            matches!(probe, Ok(Ok(_))).then_some(endpoint)
        }
    }
}

pub(crate) async fn host_list_windows(
    endpoint: &str,
    query: &ComputerUseWindowQuery,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut client =
        HostClient::connect_with_transport(endpoint, "dcc-cua-cli", SnapshotTransport::BinaryFrame)
            .await?;
    let params = json!({
        "app": query.app,
        "pid": query.process_id,
        "window_id": query.window_handle,
        "window_title": query.window_title,
        "on_screen_only": query.on_screen_only,
    });
    let response = client.request("list_windows", params).await?;
    let rows = response.value["windows"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let windows = query.filter_inventory(rows)?;
    stdoutln!("{}", serde_json::to_string_pretty(&windows)?);
    Ok(())
}

pub(crate) async fn host_list_apps(endpoint: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut client =
        HostClient::connect_with_transport(endpoint, "dcc-cua-cli", SnapshotTransport::BinaryFrame)
            .await?;
    let response = client.request("list_apps", json!({})).await?;
    stdoutln!("{}", serde_json::to_string_pretty(&response.value["apps"])?);
    Ok(())
}

pub(crate) async fn host_doctor(flags: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let snapshot_transport = snapshot_transport(flags)?;
    let mut connection = connect_host(flags, snapshot_transport).await?;
    let response = connection.client_mut().doctor().await?;
    let mut value = response.value.clone();
    value["execution_guidance"] = build_execution_guidance(&value);
    let diagnostics = serde_json::to_string_pretty(&value)?;
    let publish_result = write_stdout_line(format_args!("{diagnostics}"));
    let shutdown_result = connection.shutdown().await;
    publish_result?;
    shutdown_result?;
    let route = doctor_route(flags)?;
    if !diagnostic_route_ready(&value, route) {
        return Err(format!("CUA Host {route} diagnostics are not ready").into());
    }
    Ok(())
}

pub(crate) async fn doctor(
    driver: &ComputerUseDriver,
    flags: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut report = driver.diagnostics().await;
    let route = doctor_route(flags)?;
    let route_config = crate::cli_args::parse_host_route_config(flags)?;
    if !diagnostic_route_ready(&report, route)
        && route_config.via != HostRouteMode::Local
        && desktop_context_non_interactive()
    {
        let endpoint = HostClient::default_endpoint();
        let probe = tokio::time::timeout(std::time::Duration::from_millis(5000), async {
            let mut client = HostClient::connect_with_transport(
                &endpoint,
                "dcc-cua-doctor-probe",
                SnapshotTransport::BinaryFrame,
            )
            .await?;
            client.doctor().await
        })
        .await;
        if let Ok(Ok(host_resp)) = probe {
            let host_rep = &host_resp.value;
            report["resident_host"] = json!({
                "endpoint": endpoint,
                "reachable": true,
                "ready": host_rep["ready"],
                "routes": host_rep["routes"],
                "driver": host_rep["checks"]["driver"]["result"],
            });
            if diagnostic_route_ready(host_rep, route) {
                report["route_selected"] = json!("resident_host");
                report["ready"] = host_rep["ready"].clone();
                report["routes"] = host_rep["routes"].clone();
            }
        } else {
            report["resident_host"] = json!({
                "endpoint": endpoint,
                "reachable": false,
            });
        }
    }
    report["execution_guidance"] = build_execution_guidance(&report);
    stdoutln!("{}", serde_json::to_string_pretty(&report)?);
    if !diagnostic_route_ready(&report, route) {
        return Err(format!("CUA {route} diagnostics are not ready").into());
    }
    Ok(())
}

pub(crate) fn doctor_route(flags: &[String]) -> Result<&str, Box<dyn std::error::Error>> {
    let route = flag_value(flags, "--route").unwrap_or_else(|| "full".into());
    match route.as_str() {
        "full" => Ok("full"),
        "visual" => Ok("visual"),
        "semantic" => Ok("semantic"),
        _ => Err("--route must be full, visual, or semantic".into()),
    }
}

pub(crate) fn diagnostic_route_ready(report: &Value, route: &str) -> bool {
    if route == "full" {
        report["ready"] == true
    } else {
        report["routes"][route]["ready"] == true
    }
}

pub(crate) fn build_execution_guidance(report: &Value) -> Value {
    let resident_ready =
        report["resident_host"]["reachable"] == true && report["resident_host"]["ready"] == true;
    let route_selected_host = report["route_selected"] == "resident_host" || resident_ready;
    let local_ready = report["ready"] == true;
    let non_interactive = report["checks"]["execution_context"]["data"]["thread_desktop"]["receives_input"]
        == false
        || report["checks"]["execution_context"]["data"]["thread_desktop"]["name"]
            .as_str()
            .is_some_and(|name| !name.eq_ignore_ascii_case("default"));
    let interactive_desktop = &report["checks"]["interactive_desktop"];
    let sandbox_reasons: Vec<String> = interactive_desktop["sandbox_reasons"]
        .as_array()
        .or_else(|| interactive_desktop["data"]["sandbox_reasons"].as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let sandboxed = interactive_desktop["sandboxed"] == true
        || interactive_desktop["data"]["sandboxed"] == true
        || !sandbox_reasons.is_empty();
    let restricted_or_sandboxed = sandboxed || non_interactive;

    let mode = if route_selected_host && local_ready {
        "resident_host_ready"
    } else if local_ready {
        "interactive_ready"
    } else if non_interactive || report["routes"]["visual"]["ready"] == false {
        "locked_or_non_interactive"
    } else {
        "degraded"
    };

    let recording_guidance_summary = if restricted_or_sandboxed {
        "Sandboxed or restricted desktop environment detected. Capture and recording can degrade gracefully (for example via software WARP rendering or fallback capture routes), but running outside the sandbox in a native unlocked desktop session yields higher framerate and better visual fidelity."
    } else {
        "Sandboxed or restricted environments can degrade gracefully, but running capture and recording outside the sandbox in a native unlocked desktop session yields higher framerate and better visual fidelity."
    };

    json!({
        "mode": mode,
        "non_mouse_stealing_preferred": true,
        "recommended_tiers": [
            {
                "tier": 1,
                "route": "dcc_mcp_structured_tools",
                "steals_mouse": false,
                "works_when_locked": true,
                "when": "A typed DCC-MCP tool directly expresses the scene or application mutation."
            },
            {
                "tier": 2,
                "route": "browser_background_dom",
                "steals_mouse": false,
                "works_when_locked": true,
                "when": "Automating Chromium/Firefox via surface=browser with delivery_mode=background or owned_browser."
            },
            {
                "tier": 3,
                "route": "windows_uia_background_and_wgc",
                "steals_mouse": false,
                "works_when_locked": false,
                "when": "Desktop controls with Invoke/Toggle/Value/WM_SETTEXT patterns plus WGC capture without --activate."
            },
            {
                "tier": 4,
                "route": "private_x11_window",
                "steals_mouse": false,
                "works_when_locked": false,
                "when": "For a new Linux application, use scripts/cua_private_display.py with Xvfb and StageCut. Input stays on its own display. Requires a separately provisioned Linux environment."
            },
            {
                "tier": 5,
                "route": "deterministic_task_script",
                "steals_mouse": true,
                "works_when_locked": false,
                "when": "Depends on the steps. Semantic controls prefer background delivery, but raw pointer actions can use the foreground desktop."
            },
            {
                "tier": 6,
                "route": "foreground_physical_input",
                "steals_mouse": true,
                "works_when_locked": false,
                "when": "Last resort only for custom GL/Vulkan viewports, drag gestures, or non-UIA widgets on an unlocked console."
            }
        ],
        "recording_and_sandbox_guidance": {
            "sandboxed_environment_detected": restricted_or_sandboxed,
            "sandbox_reasons": sandbox_reasons,
            "native_unlocked_desktop_recommended": true,
            "summary": recording_guidance_summary,
        },
        "headless_and_rdp_notes": [
            "Start Resident Host on an unlocked interactive console with `dcc-cua host --keep-awake` to prevent idle sleep or screen lock during unattended runs.",
            "When disconnecting RDP without locking the session, hand the session back to console (`tscon <id> /dest:console`, admin required) or run inside a Virtual Display Driver / dedicated VM with an active desktop.",
            "Never attempt to bypass OS lock screens (`Winlogon`); when locked, route exclusively through Tier 1 (`dcc-mcp`) or Tier 2 (`browser` background DOM).",
            "Sandboxed or restricted environments can degrade gracefully (e.g., WARP software rendering or fallback capture routes), but running capture and recording outside the sandbox in a native unlocked desktop session yields higher framerate and better visual fidelity."
        ]
    })
}

#[cfg(test)]
mod tests;
