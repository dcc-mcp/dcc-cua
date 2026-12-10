use std::time::Duration;

use dcc_cua_client::LogicalTaskSession;
use dcc_cua_host::TrustedTaskAuthorizationHost;
use dcc_cua_host::browser_extension_pair::{
    DEFAULT_EXTENSION_NAME, UiaElementTarget, find_extension_toolbar_button,
    find_extensions_menu_button, find_extensions_menu_item, find_omnibox_value,
    map_uia_bounds_center_to_snapshot_px, omnibox_matches_expected_origin,
};
use serde_json::{Value, json};

use super::required_string;

pub(super) async fn dispatch_resident_extension_method(
    session: &mut LogicalTaskSession,
    resident_supports_extension_relay: bool,
    resident_extension: &mut Option<dcc_cua_host::ResidentBrowserExtensionState>,
    authorization_host: &dyn TrustedTaskAuthorizationHost,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    if resident_supports_extension_relay {
        match method {
            "browser_extension_status" => Ok(session
                .request("browser_extension_status", json!({}))
                .await
                .map_err(|error| error.to_string())?
                .value),
            "browser_extension_pair" => {
                let expected_origin = required_string(&params, "expected_origin")?.to_owned();
                let state = resident_extension.as_ref().ok_or_else(|| {
                    "resident browser extension state was not initialized for this task".to_owned()
                })?;
                state
                    .authorize_pair(authorization_host, &expected_origin)
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(session
                    .request("browser_extension_pair", params)
                    .await
                    .map_err(|error| error.to_string())?
                    .value)
            }
            _ => {
                let provider_id = required_string(&params, "provider_id")?.to_owned();
                let expected_origin = required_string(&params, "expected_origin")?.to_owned();
                let ext_method = required_string(&params, "method")?.to_owned();
                let ext_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
                let state = resident_extension.as_mut().ok_or_else(|| {
                    "resident browser extension state was not initialized for this task".to_owned()
                })?;
                state
                    .authorize_remote_call(
                        authorization_host,
                        &provider_id,
                        &expected_origin,
                        &ext_method,
                        &ext_params,
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                let value = session
                    .request("browser_extension_call", params)
                    .await
                    .map_err(|error| error.to_string())?
                    .value;
                if ext_method == "snapshot" {
                    state
                        .record_remote_snapshot(&provider_id, &expected_origin, &value)
                        .map_err(|error| error.to_string())?;
                }
                Ok(value)
            }
        }
    } else if method == "browser_extension_status" {
        let state = resident_extension.as_ref().ok_or_else(|| {
            "resident browser extension state was not initialized for this task".to_owned()
        })?;
        Ok(state.status().await)
    } else if method == "browser_extension_pair" {
        if params.get("expected_tab_id").is_some() {
            return Err(
                "exact-tab pairing requires a current resident Host extension relay".into(),
            );
        }
        let expected_origin = required_string(&params, "expected_origin")?.to_owned();
        let extension_name = params
            .get("extension_name")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_EXTENSION_NAME)
            .to_owned();
        let activate_if_needed = params
            .get("activate_if_needed")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let timeout_ms = params
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(10_000);
        let state = resident_extension.as_ref().ok_or_else(|| {
            "resident browser extension state was not initialized for this task".to_owned()
        })?;
        state
            .authorize_pair(authorization_host, &expected_origin)
            .await
            .map_err(|error| error.to_string())?;
        legacy_resident_extension_pair(
            session,
            state,
            &expected_origin,
            &extension_name,
            activate_if_needed,
            timeout_ms,
        )
        .await
    } else {
        let provider_id = required_string(&params, "provider_id")?.to_owned();
        let expected_origin = required_string(&params, "expected_origin")?.to_owned();
        let ext_method = required_string(&params, "method")?.to_owned();
        let ext_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
        let timeout_ms = params
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(10_000);
        let foreground_ready = if ext_method == "snapshot"
            || dcc_cua_host::is_browser_task_group_lookup(&ext_method)
        {
            true
        } else {
            let window_state = session
                .request("get_window_state", json!({}))
                .await
                .map_err(|error| error.to_string())?;
            let state = window_state
                .value
                .get("state")
                .unwrap_or(&window_state.value);
            let fg = state
                .get("is_foreground")
                .or_else(|| state.get("foreground"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let on_screen = state
                .get("is_on_screen")
                .or_else(|| state.get("on_screen"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let minimized = state
                .get("is_minimized")
                .or_else(|| state.get("minimized"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            fg && on_screen && !minimized
        };
        let state = resident_extension.as_mut().ok_or_else(|| {
            "resident browser extension state was not initialized for this task".to_owned()
        })?;
        state
            .call(
                authorization_host,
                foreground_ready,
                &provider_id,
                &expected_origin,
                &ext_method,
                &ext_params,
                timeout_ms,
            )
            .await
            .map_err(|error| error.to_string())
    }
}

/// Exact-origin `browser_extension_pair` fallback when connected to an older
/// Resident Host that does not yet advertise `browser_extension_resident_relay_v1`.
async fn legacy_resident_extension_pair(
    session: &mut LogicalTaskSession,
    state: &dcc_cua_host::ResidentBrowserExtensionState,
    expected_origin: &str,
    extension_name: &str,
    activate_if_needed: bool,
    timeout_ms: u64,
) -> Result<Value, String> {
    let find_matching = |status: &Value| -> Option<Value> {
        status
            .get("providers")
            .and_then(Value::as_array)
            .and_then(|providers| {
                providers.iter().find_map(|provider| {
                    let origin = provider
                        .get("pairing")
                        .and_then(|pairing| pairing.get("origin"))
                        .and_then(Value::as_str)?;
                    (origin == expected_origin).then(|| provider.clone())
                })
            })
    };

    let initial_status = state.status().await;
    if let Some(existing) = find_matching(&initial_status) {
        return Ok(json!({
            "type": "browser_extension_pair",
            "paired": true,
            "already_paired": true,
            "trigger": "already_paired",
            "provider_id": existing.get("provider_id").cloned().unwrap_or(Value::Null),
            "origin": expected_origin,
            "capabilities": existing.get("capabilities").cloned().unwrap_or_else(|| json!([])),
            "window_binding": initial_status.get("window_binding").cloned().unwrap_or(Value::Null),
        }));
    }

    let window_state = session
        .request("get_window_state", json!({}))
        .await
        .map_err(|error| error.to_string())?
        .value;
    let ws = window_state.get("state").unwrap_or(&window_state);
    let fg = ws
        .get("is_foreground")
        .or_else(|| ws.get("foreground"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let minimized = ws
        .get("is_minimized")
        .or_else(|| ws.get("minimized"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if (!fg || minimized) && activate_if_needed {
        if minimized {
            let restore_res = session
                .request(
                    "change_window_state",
                    json!({ "operation": "restore_activate" }),
                )
                .await;
            tokio::time::sleep(Duration::from_millis(220)).await;
            if let Err(restore_err) = restore_res {
                let recheck = session
                    .request("get_window_state", json!({}))
                    .await
                    .map_err(|error| error.to_string())?
                    .value;
                let rws = recheck.get("state").unwrap_or(&recheck);
                let still_min = rws
                    .get("is_minimized")
                    .or_else(|| rws.get("minimized"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let now_fg = rws
                    .get("is_foreground")
                    .or_else(|| rws.get("foreground"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if still_min {
                    return Err(restore_err.to_string());
                }
                if !now_fg {
                    let _ = session
                        .request("change_window_state", json!({ "operation": "activate" }))
                        .await
                        .map_err(|error| error.to_string())?;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        } else {
            let _ = session
                .request("change_window_state", json!({ "operation": "activate" }))
                .await
                .map_err(|error| error.to_string())?;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    let ax = session
        .request(
            "accessibility_snapshot",
            json!({ "max_depth": 10, "max_nodes": 400 }),
        )
        .await
        .map_err(|error| error.to_string())?
        .value;
    let obs_id = ax
        .get("observation_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "accessibility snapshot returned no observation_id".to_owned())?
        .to_owned();
    let ax_state_id = ax
        .get("accessibility_state_id")
        .and_then(Value::as_str)
        .unwrap_or(&obs_id)
        .to_owned();
    let omnibox = find_omnibox_value(&ax).ok_or_else(|| {
        "extension_pair_origin_unverified: could not read browser address bar (OmniboxViewViews) before clicking extension"
            .to_owned()
    })?;
    let verified_omnibox_origin =
        omnibox_matches_expected_origin(&omnibox, expected_origin).map_err(|e| e.to_string())?;

    let trigger = if let Some(button) = find_extension_toolbar_button(&ax, extension_name) {
        click_uia_or_pixel(session, obs_id, ax_state_id, &button).await?;
        "toolbar_action_view"
    } else if let Some(menu_button) = find_extensions_menu_button(&ax) {
        click_uia_or_pixel(session, obs_id, ax_state_id, &menu_button).await?;
        tokio::time::sleep(Duration::from_millis(350)).await;
        let menu_ax = session
            .request(
                "accessibility_snapshot",
                json!({ "max_depth": 12, "max_nodes": 400 }),
            )
            .await
            .map_err(|error| error.to_string())?
            .value;
        let menu_obs_id = menu_ax
            .get("observation_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "extensions menu snapshot returned no observation_id".to_owned())?
            .to_owned();
        let menu_state_id = menu_ax
            .get("accessibility_state_id")
            .and_then(Value::as_str)
            .unwrap_or(&menu_obs_id)
            .to_owned();
        let item = find_extensions_menu_item(&menu_ax, extension_name).ok_or_else(|| {
            format!(
                "extension_toolbar_button_not_found: opened Extensions menu but did not find {extension_name:?}"
            )
        })?;
        click_uia_or_pixel(session, menu_obs_id, menu_state_id, &item).await?;
        "extensions_menu"
    } else {
        return Err(format!(
            "extension_toolbar_button_not_found: could not locate {extension_name:?} or browser Extensions button in toolbar"
        ));
    };

    let bounded = timeout_ms.clamp(1_000, 30_000);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(bounded);
    loop {
        let status = state.status().await;
        if let Some(matched) = find_matching(&status) {
            return Ok(json!({
                "type": "browser_extension_pair",
                "paired": true,
                "already_paired": false,
                "trigger": trigger,
                "observed_omnibox_origin": verified_omnibox_origin,
                "provider_id": matched.get("provider_id").cloned().unwrap_or(Value::Null),
                "origin": expected_origin,
                "capabilities": matched.get("capabilities").cloned().unwrap_or_else(|| json!([])),
                "window_binding": status.get("window_binding").cloned().unwrap_or(Value::Null),
            }));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "extension_pair_timeout: clicked {extension_name:?} ({trigger}) on verified {verified_omnibox_origin}, but no matching Native Messaging provider registered within {bounded} ms (if running from an elevated/sandboxed shell against a Medium-IL browser, restart Resident Host with dcc-cua 1.24.0+ to enable browser_extension_resident_relay_v1)"
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn click_uia_or_pixel(
    session: &mut LogicalTaskSession,
    obs: String,
    state_id: String,
    target: &UiaElementTarget,
) -> Result<(), String> {
    let semantic_res = session
        .request(
            "execute_action",
            json!({
                "observation_id": obs,
                "accessibility_state_id": state_id,
                "action": {
                    "action": "click",
                    "input_kind": "semantic",
                    "intent": "Pair authorized browser extension for exact origin",
                    "element_token": target.element_token,
                    "element_index": target.element_index,
                    "delivery_mode": "foreground",
                },
                "capture_after": false,
            }),
        )
        .await;
    if semantic_res.is_ok() {
        return Ok(());
    }
    let semantic_err = semantic_res.unwrap_err().to_string();
    let Some(bounds) = target.bounds else {
        return Err(semantic_err);
    };
    let px_snap = session
        .request("snapshot", json!({}))
        .await
        .map_err(|_| semantic_err.clone())?
        .value;
    let px_obs = px_snap
        .get("observation_id")
        .and_then(Value::as_str)
        .ok_or_else(|| semantic_err.clone())?;
    let (cx, cy) = map_uia_bounds_center_to_snapshot_px(bounds, &px_snap)
        .ok_or_else(|| semantic_err.clone())?;
    session
        .request(
            "execute_action",
            json!({
                "observation_id": px_obs,
                "action": {
                    "action": "click",
                    "input_kind": "raw_input",
                    "intent": "navigate",
                    "delivery_mode": "foreground",
                    "x": cx,
                    "y": cy,
                },
                "capture_after": false,
            }),
        )
        .await
        .map_err(|error| format!("{semantic_err}; pixel fallback failed: {error}"))?;
    Ok(())
}
