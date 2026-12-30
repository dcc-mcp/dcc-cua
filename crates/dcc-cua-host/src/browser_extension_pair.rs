use std::time::{Duration, Instant};

use dcc_cua_core::ComputerUseAction;
use serde_json::{Value, json};

use crate::browser_extension::browser_extension_registry;
use crate::{
    HostError, HostProtocolErrorCode, HostSecurityServices, HostSession,
    request_handler::{acquire_raw_input_turn, revalidate_queued_window_mutation},
};

pub const DEFAULT_EXTENSION_NAME: &str = "DCC-CUA Browser Provider";
const MIN_PAIR_TIMEOUT_MS: u64 = 1_000;
const MAX_PAIR_TIMEOUT_MS: u64 = 30_000;
const PAIR_POLL_INTERVAL: Duration = Duration::from_millis(200);
const EXTENSIONS_MENU_SETTLE: Duration = Duration::from_millis(350);
const ACTIVATE_SETTLE: Duration = Duration::from_millis(180);

#[derive(Debug, Clone, PartialEq)]
pub struct UiaElementTarget {
    pub element_token: String,
    pub element_index: Option<u32>,
    pub name: String,
    pub class_name: Option<String>,
    pub bounds: Option<[f64; 4]>,
}

/// Map the center of a UIA virtual-desktop bounding box `[x, y, width, height]`
/// into the `coordinate_space` image pixel coordinates of a fresh `snapshot`.
#[must_use]
pub fn map_uia_bounds_center_to_snapshot_px(
    bounds: [f64; 4],
    snapshot: &Value,
) -> Option<(f64, f64)> {
    let cs = snapshot.get("coordinate_space")?;
    let img_w = cs.get("width").and_then(Value::as_f64)?;
    let img_h = cs.get("height").and_then(Value::as_f64)?;
    let sr = cs.get("source_rect")?.as_array()?;
    if sr.len() != 4 || img_w <= 0.0 || img_h <= 0.0 {
        return None;
    }
    let sx = sr[0].as_f64()?;
    let sy = sr[1].as_f64()?;
    let sw = sr[2].as_f64()?;
    let sh = sr[3].as_f64()?;
    if sw <= 0.0 || sh <= 0.0 {
        return None;
    }
    let cx = ((bounds[0] + bounds[2] * 0.5) - sx) * (img_w / sw);
    let cy = ((bounds[1] + bounds[3] * 0.5) - sy) * (img_h / sh);
    if !cx.is_finite() || !cy.is_finite() || cx < 0.0 || cy < 0.0 || cx > img_w || cy > img_h {
        return None;
    }
    Some((cx, cy))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedOrigin {
    scheme: String,
    host: String,
    port: u16,
}

fn parse_host_and_port(authority: &str, default_port: u16) -> Option<(String, u16)> {
    if authority.is_empty()
        || authority.contains('@')
        || authority
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        if host.is_empty() {
            return None;
        }
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            default_port
        } else {
            let port_str = after.strip_prefix(':')?;
            let port: u16 = port_str.parse().ok()?;
            if port == 0 {
                return None;
            }
            port
        };
        return Some((format!("[{}]", host.to_ascii_lowercase()), port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port_str)) if !host.contains(':') => {
            let port: u16 = port_str.parse().ok()?;
            if port == 0 {
                return None;
            }
            (host, port)
        }
        Some(_) => return None,
        None => (authority, default_port),
    };
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

fn parse_expected_origin(expected_origin: &str) -> Result<ParsedOrigin, HostError> {
    let trimmed = expected_origin.trim();
    if trimmed != expected_origin || trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(HostError::Protocol(
            "expected_origin must be a bounded http(s) origin without whitespace".into(),
        ));
    }
    let (scheme, rest, default_port) = if let Some(rest) = trimmed.strip_prefix("https://") {
        ("https", rest, 443_u16)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        ("http", rest, 80_u16)
    } else {
        return Err(HostError::Protocol(
            "expected_origin must start with http:// or https://".into(),
        ));
    };
    if rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return Err(HostError::Protocol(
            "expected_origin must not contain path, query, or fragment".into(),
        ));
    }
    let (host, port) = parse_host_and_port(rest, default_port).ok_or_else(|| {
        HostError::Protocol("expected_origin contains an invalid host or port".into())
    })?;
    Ok(ParsedOrigin {
        scheme: scheme.to_owned(),
        host,
        port,
    })
}

/// Strictly verify that the browser address bar (`OmniboxViewViews`) currently
/// displays a URL whose origin matches `expected_origin`.
///
/// Fails closed on empty values, search queries (whitespace), internal browser
/// schemes (`chrome://`, `edge://`, `about:`, `file://`, `javascript:`, `data:`),
/// userinfo phishing (`https://allowed.com@evil.com`), and scheme/host/port
/// mismatches. Returns a sanitized `scheme://host[:port]` string without path
/// or query contents.
pub fn omnibox_matches_expected_origin(
    omnibox_value: &str,
    expected_origin: &str,
) -> Result<String, HostError> {
    let expected = parse_expected_origin(expected_origin)?;
    let raw = omnibox_value.trim();
    if raw.is_empty() || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "extension_pair_origin_mismatch: browser address bar is empty or contains a non-URL search query",
        ));
    }
    let lower = raw.to_ascii_lowercase();
    for forbidden in [
        "chrome://",
        "edge://",
        "about:",
        "file://",
        "javascript:",
        "data:",
        "view-source:",
        "chrome-extension://",
        "moz-extension://",
        "ftp://",
    ] {
        if lower.starts_with(forbidden) {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "extension_pair_origin_mismatch: internal or non-http(s) browser page cannot be auto-paired",
            ));
        }
    }

    let (observed_scheme, authority_and_rest, default_port) = if let Some(rest) =
        raw.strip_prefix("https://").or_else(|| {
            lower
                .starts_with("https://")
                .then(|| &raw["https://".len()..])
        }) {
        ("https", rest, 443_u16)
    } else if let Some(rest) = raw.strip_prefix("http://").or_else(|| {
        lower
            .starts_with("http://")
            .then(|| &raw["http://".len()..])
    }) {
        ("http", rest, 80_u16)
    } else {
        // Modern Chrome elides "https://" in the Omnibox for HTTPS tabs,
        // while explicitly rendering "http://" for insecure HTTP tabs.
        // Fail closed if the caller expects http:// or if another scheme is present.
        if raw.contains("://") {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "extension_pair_origin_mismatch: unsupported URL scheme in browser address bar",
            ));
        }
        if expected.scheme != "https" {
            return Err(HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "extension_pair_origin_mismatch: address bar omitted scheme, which cannot prove an http:// origin",
            ));
        }
        ("https", raw, 443_u16)
    };

    let authority_end = authority_and_rest
        .find(['/', '?', '#'])
        .unwrap_or(authority_and_rest.len());
    let authority = &authority_and_rest[..authority_end];
    let (observed_host, observed_port) =
        parse_host_and_port(authority, default_port).ok_or_else(|| {
            HostError::coded_protocol(
                HostProtocolErrorCode::TaskAuthorizationDenied,
                "extension_pair_origin_mismatch: browser address bar does not contain a valid host",
            )
        })?;

    if observed_scheme != expected.scheme
        || observed_host != expected.host
        || observed_port != expected.port
    {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            format!(
                "extension_pair_origin_mismatch: active browser tab host {observed_scheme}://{observed_host} does not match authorized expected_origin {expected_origin}"
            ),
        ));
    }

    let formatted = if (observed_scheme == "https" && observed_port == 443)
        || (observed_scheme == "http" && observed_port == 80)
    {
        format!("{observed_scheme}://{observed_host}")
    } else {
        format!("{observed_scheme}://{observed_host}:{observed_port}")
    };
    Ok(formatted)
}

fn walk_uia_nodes<'a>(value: &'a Value, out: &mut Vec<&'a serde_json::Map<String, Value>>) {
    match value {
        Value::Object(map) => {
            if map.contains_key("role") || map.contains_key("class_name") {
                out.push(map);
            }
            if let Some(elements) = map.get("elements") {
                walk_uia_nodes(elements, out);
            }
            if let Some(children) = map.get("children") {
                walk_uia_nodes(children, out);
            }
            if let Some(root) = map.get("root") {
                walk_uia_nodes(root, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_uia_nodes(item, out);
            }
        }
        _ => {}
    }
}

fn str_field<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> &'a str {
    map.get(key).and_then(Value::as_str).unwrap_or("")
}

fn target_from_node(map: &serde_json::Map<String, Value>) -> Option<UiaElementTarget> {
    if map.get("enabled").and_then(Value::as_bool) == Some(false)
        || map.get("offscreen").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let parsed_bounds = if let Some(bounds) = map.get("bounds") {
        let rect = bounds.as_object()?;
        let x = rect.get("x").and_then(Value::as_f64)?;
        let y = rect.get("y").and_then(Value::as_f64)?;
        let width = rect.get("width").and_then(Value::as_f64)?;
        let height = rect.get("height").and_then(Value::as_f64)?;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        Some([x, y, width, height])
    } else {
        None
    };
    let token = map
        .get("element_token")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())?
        .to_owned();
    let element_index = map
        .get("element_index")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok());
    let name = str_field(map, "name").to_owned();
    let class_name = map
        .get("class_name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Some(UiaElementTarget {
        element_token: token,
        element_index,
        name,
        class_name,
        bounds: parsed_bounds,
    })
}

/// Extract the active tab URL text from a Chromium/Edge accessibility tree.
#[must_use]
pub fn find_omnibox_value(root: &Value) -> Option<String> {
    let mut nodes = Vec::new();
    walk_uia_nodes(root, &mut nodes);

    // 1. Locale-independent Chromium/Edge Omnibox class name
    for node in &nodes {
        if str_field(node, "class_name") == "OmniboxViewViews" {
            let value = str_field(node, "value").trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    // 2. Fallback by standard browser address-bar accessible names
    for node in &nodes {
        if !str_field(node, "role").eq_ignore_ascii_case("edit") {
            continue;
        }
        let name = str_field(node, "name").to_ascii_lowercase();
        let is_address_bar = name.contains("address and search bar")
            || name.contains("search or enter web address")
            || str_field(node, "name").contains("地址和搜索栏");
        if is_address_bar {
            let value = str_field(node, "value").trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn name_matches_extension(node_name: &str, extension_name: &str) -> bool {
    let expected = extension_name.trim().to_ascii_lowercase();
    if expected.is_empty() {
        return false;
    }
    let first_line = node_name
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if first_line == expected || first_line.starts_with(&expected) {
        return true;
    }
    // After the DCC-CUA extension calls `browser.action.setTitle(...)`, Chromium replaces
    // "DCC-CUA Browser Provider" with dynamic status tooltips like "DCC-CUA: unpaired — ...".
    expected == DEFAULT_EXTENSION_NAME.to_ascii_lowercase() && first_line.starts_with("dcc-cua:")
}

/// Locate a pinned `DCC-CUA Browser Provider` button on the browser toolbar.
#[must_use]
pub fn find_extension_toolbar_button(
    root: &Value,
    extension_name: &str,
) -> Option<UiaElementTarget> {
    let mut nodes = Vec::new();
    walk_uia_nodes(root, &mut nodes);

    // Prefer exact Chromium ToolbarActionView button first.
    for node in &nodes {
        if str_field(node, "class_name") == "ToolbarActionView"
            && str_field(node, "role").eq_ignore_ascii_case("button")
            && name_matches_extension(str_field(node, "name"), extension_name)
            && let Some(target) = target_from_node(node)
        {
            return Some(target);
        }
    }
    // Fallback to any visible Button whose first accessible-name line matches.
    for node in &nodes {
        if str_field(node, "role").eq_ignore_ascii_case("button")
            && name_matches_extension(str_field(node, "name"), extension_name)
            && let Some(target) = target_from_node(node)
        {
            return Some(target);
        }
    }
    None
}

/// Locate Chrome/Edge's Extensions puzzle button when the extension icon is unpinned.
#[must_use]
pub fn find_extensions_menu_button(root: &Value) -> Option<UiaElementTarget> {
    let mut nodes = Vec::new();
    walk_uia_nodes(root, &mut nodes);

    for node in &nodes {
        if str_field(node, "class_name") == "ExtensionsToolbarButton"
            && str_field(node, "role").eq_ignore_ascii_case("button")
            && let Some(target) = target_from_node(node)
        {
            return Some(target);
        }
    }
    for node in &nodes {
        if !str_field(node, "role").eq_ignore_ascii_case("button") {
            continue;
        }
        let name = str_field(node, "name").trim();
        if (name.eq_ignore_ascii_case("Extensions") || name == "扩展程序")
            && let Some(target) = target_from_node(node)
        {
            return Some(target);
        }
    }
    None
}

/// Locate the extension action entry inside an opened Chrome/Edge Extensions popup menu.
#[must_use]
pub fn find_extensions_menu_item(root: &Value, extension_name: &str) -> Option<UiaElementTarget> {
    let mut nodes = Vec::new();
    walk_uia_nodes(root, &mut nodes);

    for node in &nodes {
        let role = str_field(node, "role");
        let is_invocable = role.eq_ignore_ascii_case("button")
            || role.eq_ignore_ascii_case("menuitem")
            || role.eq_ignore_ascii_case("listitem");
        if !is_invocable {
            continue;
        }
        // Skip the toolbar itself if already searched; match menu action item.
        if str_field(node, "class_name") == "ToolbarActionView" {
            continue;
        }
        let raw_name = str_field(node, "name");
        let lower = raw_name.to_ascii_lowercase();
        if lower.contains("more actions")
            || lower.contains("pin")
            || raw_name.contains("更多操作")
            || raw_name.contains("固定")
        {
            continue;
        }
        if name_matches_extension(raw_name, extension_name)
            && let Some(target) = target_from_node(node)
        {
            return Some(target);
        }
    }
    None
}

fn provider_matches_tab(
    provider: &Value,
    expected_origin: &str,
    expected_tab_id: Option<u64>,
) -> bool {
    let pairing = &provider["pairing"];
    pairing["origin"].as_str() == Some(expected_origin)
        && expected_tab_id.is_none_or(|tab_id| pairing["tab_id"].as_u64() == Some(tab_id))
}

fn find_matching_providers(
    status: &Value,
    expected_origin: &str,
    expected_tab_id: Option<u64>,
) -> Vec<Value> {
    let Some(providers) = status.get("providers").and_then(Value::as_array) else {
        return Vec::new();
    };
    providers
        .iter()
        .filter(|provider| provider_matches_tab(provider, expected_origin, expected_tab_id))
        .cloned()
        .collect()
}

fn find_mismatched_providers(
    status: &Value,
    expected_origin: &str,
    expected_tab_id: Option<u64>,
    prior_ids: &[String],
) -> Vec<(String, String)> {
    let Some(providers) = status.get("providers").and_then(Value::as_array) else {
        return Vec::new();
    };
    providers
        .iter()
        .filter_map(|provider| {
            let id = provider.get("provider_id").and_then(Value::as_str)?;
            if prior_ids.iter().any(|prior| prior == id) {
                return None;
            }
            let origin = provider
                .get("pairing")
                .and_then(|pairing| pairing.get("origin"))
                .and_then(Value::as_str)?;
            (!provider_matches_tab(provider, expected_origin, expected_tab_id))
                .then(|| (id.to_owned(), origin.to_owned()))
        })
        .collect()
}

fn provider_ids(status: &Value) -> Vec<String> {
    status
        .get("providers")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.get("provider_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn build_semantic_click(
    observation_id: String,
    target: &UiaElementTarget,
) -> Result<ComputerUseAction, HostError> {
    serde_json::from_value(json!({
        "action": "click",
        "observation_id": observation_id,
        "element_token": target.element_token,
        "element_index": target.element_index,
        "delivery_mode": "foreground",
    }))
    .map_err(|error| HostError::Protocol(format!("invalid extension pair click action: {error}")))
}

pub(crate) fn build_pixel_click(
    observation_id: String,
    x: f64,
    y: f64,
) -> Result<ComputerUseAction, HostError> {
    serde_json::from_value(json!({
        "action": "click",
        "observation_id": observation_id,
        "x": x,
        "y": y,
        "delivery_mode": "foreground",
    }))
    .map_err(|error| {
        HostError::Protocol(format!(
            "invalid extension pair pixel click action: {error}"
        ))
    })
}

async fn click_uia_or_pixel(
    host: &mut HostSession,
    observation_id: String,
    target: &UiaElementTarget,
) -> Result<bool, HostError> {
    // Pairing opens a real browser menu and sends foreground input. Keep it on
    // the same process-wide input turn as every other native mutation so a
    // human takeover or another CUA writer cannot race the extension click.
    let _input_turn = acquire_raw_input_turn(true).await?;
    revalidate_queued_window_mutation(host).await?;
    let click = build_semantic_click(observation_id, target)?;
    let semantic_res = host
        .session
        .perform_action_with_deadline(&click, None)
        .await;
    match host.finish_observation_sensitive_attempt(semantic_res) {
        Ok(_) => Ok(false),
        Err(semantic_err) => {
            // Chrome's ToolbarActionView / ExtensionsToolbarButton often rejects programmatic
            // UIA ExpandCollapsePattern::Expand() with HRESULT E_FAIL. Fall back to one bounded
            // foreground click at the verified UIA element's bounds center mapped into a fresh
            // exact-window snapshot's coordinate_space.
            let Some(bounds) = target.bounds else {
                return Err(semantic_err.into());
            };
            let snap_res = match host
                .session
                .screenshot_pixels_only_with_diagnostics(false)
                .await
            {
                Ok(shot) => Ok(shot),
                Err(_) => host.session.screenshot_with_bounds(1, 1).await,
            };
            let screenshot = match host.finish_observation_sensitive_attempt(snap_res) {
                Ok(shot) => shot,
                Err(_) => return Err(semantic_err.into()),
            };
            let snap_val = json!({
                "coordinate_space": screenshot.observation.coordinate_space(),
            });
            let Some((cx, cy)) = map_uia_bounds_center_to_snapshot_px(bounds, &snap_val) else {
                return Err(semantic_err.into());
            };
            let px_click = build_pixel_click(screenshot.observation.observation_id, cx, cy)?;
            let px_res = host
                .session
                .perform_action_with_deadline(&px_click, None)
                .await;
            let _ = host.finish_observation_sensitive_attempt(px_res)?;
            Ok(true)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_browser_extension_pair(
    host: &mut HostSession,
    services: &HostSecurityServices,
    session_id: &str,
    expected_origin: &str,
    expected_tab_id: Option<u64>,
    extension_name: &str,
    activate_if_needed: bool,
    timeout_ms: u64,
) -> Result<Value, HostError> {
    parse_expected_origin(expected_origin)?;
    if expected_tab_id.is_some_and(|id| !crate::valid_extension_tab_id(id)) {
        return Err(HostError::Protocol(
            "expected_tab_id must be a positive safe browser tab ID".into(),
        ));
    }
    host.require_task_authorized_method("browser_extension_pair")?;
    host.require_allowed_browser_origin(expected_origin)?;
    if !host.allow_browser_input {
        return Err(HostError::coded_protocol(
            HostProtocolErrorCode::BrowserInputNotGranted,
            "browser input is not granted for the logical task session",
        ));
    }

    // Authorize the independent exact-origin `browser_extension_pair` action scope.
    let requires_local_auth = !(host.task_authorization.is_none()
        && services.task_authorization_host.is_none()
        && services.confirmation_host.is_none()
        && host.allow_browser_extension);
    if requires_local_auth {
        crate::extension_input::authorize(
            host,
            services,
            session_id,
            json!({
                "action": "browser_extension_pair",
                "input_kind": "browser",
                "authorization_category": "external_effect",
                "browser_origin": expected_origin,
            }),
            "browser-extension-pair",
        )
        .await?;
    }

    let registry = browser_extension_registry();
    let initial_status = registry.status_for_process(host.target_process_id).await;
    for existing in find_matching_providers(&initial_status, expected_origin, expected_tab_id) {
        if let Some(provider_id) = existing.get("provider_id").and_then(Value::as_str)
            && registry
                .claim(
                    provider_id,
                    host.target_process_id,
                    host.target_window_handle,
                    expected_origin,
                    &host.capability,
                )
                .await
                .is_ok()
        {
            return Ok(json!({
                "type": "browser_extension_pair",
                "paired": true,
                "already_paired": true,
                "trigger": "already_paired",
                "provider_id": provider_id,
                "tab_id": existing["pairing"]["tab_id"],
                "origin": expected_origin,
                "capabilities": existing.get("capabilities").cloned().unwrap_or_else(|| json!([])),
                "window_binding": {
                    "process_id": host.target_process_id,
                    "window_handle": host.target_window_handle,
                },
            }));
        }
    }
    let prior_ids = provider_ids(&initial_status);

    // Ensure the exact bound browser window is visible/foreground when permitted.
    // Note: Windows `restore_activate` performs a single SetForegroundWindow after unminimizing,
    // whereas `activate` runs the full 3-phase raise + AttachThreadInput foreground path.
    let state = host.session.window_state().await;
    let state = host.finish_observation_sensitive_attempt(state)?;
    host.observe_target_state(&state);
    let availability = dcc_cua_core::ComputerUseTargetAvailability::from_window_state(&state);
    if (!availability.foreground || availability.minimized) && activate_if_needed {
        if availability.minimized {
            if !host.allow_restore_activate {
                return Err(HostError::Protocol(
                    "target_minimized: exact browser window is minimized and restore_activate is not granted"
                        .into(),
                ));
            }
            let restored = host.session.restore_activate().await;
            let restore_res = host.finish_observation_sensitive_attempt(restored);
            tokio::time::sleep(ACTIVATE_SETTLE).await;
            if restore_res.is_err() {
                let recheck = host.session.window_state().await;
                let recheck = host.finish_observation_sensitive_attempt(recheck)?;
                host.observe_target_state(&recheck);
                let after =
                    dcc_cua_core::ComputerUseTargetAvailability::from_window_state(&recheck);
                if after.minimized {
                    restore_res?;
                } else if !after.foreground {
                    let activated = host.session.activate().await;
                    let _ = host.finish_observation_sensitive_attempt(activated)?;
                    tokio::time::sleep(ACTIVATE_SETTLE).await;
                }
            }
        } else {
            let activated = host.session.activate().await;
            let _ = host.finish_observation_sensitive_attempt(activated)?;
            tokio::time::sleep(ACTIVATE_SETTLE).await;
        }
    }

    // Step 1: Fresh UIA observation + mandatory pre-click Omnibox origin gate.
    let root = host.session.accessibility_snapshot(400, 10).await;
    let root = host.finish_observation_sensitive_attempt(root)?;
    let observation_id = host
        .session
        .latest_observation_id()
        .ok_or_else(|| {
            HostError::Protocol("accessibility snapshot returned no observation".into())
        })?
        .to_owned();
    let omnibox_value = find_omnibox_value(&root).ok_or_else(|| {
        HostError::coded_protocol(
            HostProtocolErrorCode::TaskAuthorizationDenied,
            "extension_pair_origin_unverified: could not read browser address bar (OmniboxViewViews) before clicking extension",
        )
    })?;
    let verified_omnibox_origin = omnibox_matches_expected_origin(&omnibox_value, expected_origin)?;

    // Step 2: Locate and trigger the exact extension action button (pinned or Extensions menu).
    let trigger = if let Some(toolbar_button) = find_extension_toolbar_button(&root, extension_name)
    {
        let used_pixel = click_uia_or_pixel(host, observation_id, &toolbar_button).await?;
        if used_pixel {
            "toolbar_action_view_pixel_fallback"
        } else {
            "toolbar_action_view"
        }
    } else if let Some(menu_button) = find_extensions_menu_button(&root) {
        let _ = click_uia_or_pixel(host, observation_id, &menu_button).await?;
        tokio::time::sleep(EXTENSIONS_MENU_SETTLE).await;

        let menu_root = host.session.accessibility_snapshot(400, 12).await;
        let menu_root = host.finish_observation_sensitive_attempt(menu_root)?;
        let menu_obs_id = host
            .session
            .latest_observation_id()
            .ok_or_else(|| {
                HostError::Protocol("extensions menu snapshot returned no observation".into())
            })?
            .to_owned();
        let item = find_extensions_menu_item(&menu_root, extension_name).ok_or_else(|| {
            HostError::Protocol(format!(
                "extension_toolbar_button_not_found: opened Extensions menu but did not find {extension_name:?}"
            ))
        })?;
        let used_pixel = click_uia_or_pixel(host, menu_obs_id, &item).await?;
        if used_pixel {
            "extensions_menu_pixel_fallback"
        } else {
            "extensions_menu"
        }
    } else {
        return Err(HostError::Protocol(format!(
            "extension_toolbar_button_not_found: could not locate {extension_name:?} or browser Extensions button in toolbar"
        )));
    };
    host.invalidate_observations();

    // Step 3: Wait for Native Messaging registration and strictly verify browser-reported origin.
    let bounded_timeout = timeout_ms.clamp(MIN_PAIR_TIMEOUT_MS, MAX_PAIR_TIMEOUT_MS);
    let lease_remaining = host
        .task_authorization
        .as_ref()
        .map(|lease| {
            lease
                .expires_at_unix_ms
                .saturating_sub(crate::session_events::observed_at_millis())
        })
        .unwrap_or(bounded_timeout);
    let deadline = Instant::now() + Duration::from_millis(bounded_timeout.min(lease_remaining));

    loop {
        let status = registry.status_for_process(host.target_process_id).await;
        for matched in find_matching_providers(&status, expected_origin, expected_tab_id) {
            if let Some(provider_id) = matched.get("provider_id").and_then(Value::as_str)
                && registry
                    .claim(
                        provider_id,
                        host.target_process_id,
                        host.target_window_handle,
                        expected_origin,
                        &host.capability,
                    )
                    .await
                    .is_ok()
            {
                return Ok(json!({
                    "type": "browser_extension_pair",
                    "paired": true,
                    "already_paired": false,
                    "trigger": trigger,
                    "observed_omnibox_origin": verified_omnibox_origin,
                    "provider_id": provider_id,
                    "tab_id": matched["pairing"]["tab_id"],
                    "origin": expected_origin,
                    "capabilities": matched.get("capabilities").cloned().unwrap_or_else(|| json!([])),
                    "window_binding": {
                        "process_id": host.target_process_id,
                        "window_handle": host.target_window_handle,
                    },
                }));
            }
        }
        // Revoke a newly registered provider for this window if its origin or tab differs.
        for (bad_id, bad_origin) in
            find_mismatched_providers(&status, expected_origin, expected_tab_id, &prior_ids)
        {
            if registry
                .unpair_if_owned_mismatch(
                    &bad_id,
                    &bad_origin,
                    host.target_process_id,
                    host.target_window_handle,
                    &host.capability,
                )
                .await
            {
                return Err(HostError::coded_protocol(
                    HostProtocolErrorCode::TaskAuthorizationDenied,
                    if bad_origin == expected_origin {
                        "extension_pair_tab_mismatch: the selected tab did not match expected_tab_id; pairing was revoked".into()
                    } else {
                        format!(
                            "extension_pair_origin_mismatch: paired tab reported origin {bad_origin} instead of authorized {expected_origin}; pairing was revoked"
                        )
                    },
                ));
            }
        }
        if Instant::now() >= deadline {
            return Err(HostError::Protocol(format!(
                "extension_pair_timeout: clicked {extension_name:?} ({trigger}) on verified {verified_omnibox_origin}, but no matching Native Messaging provider registered within {bounded_timeout} ms"
            )));
        }
        tokio::time::sleep(PAIR_POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests;
