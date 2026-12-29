//! Bind a semantic UIA Allow to one verified plug-in. No coordinates, directory
//! trust, generic click grant, or caller-supplied file name is accepted here.
use super::*;
use crate::maya_plugin::{MayaPluginPin, PLUGIN, TITLE, declined, executable, open_verified};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

fn unique(nodes: &[Value], predicate: impl Fn(&Value) -> bool) -> Option<&Value> {
    let found: Vec<_> = nodes.iter().filter(|node| predicate(node)).collect();
    let first = *found.first()?;
    if found.len() == 1 {
        return Some(first);
    }
    // Qt UIA can publish the same dialog control twice when the dialog and
    // its document scope are both present. Treat exact semantic duplicates as
    // one control. Distinct bounds, names or state remain ambiguous.
    let normalized = |node: &Value| {
        let mut copy = node.clone();
        if let Some(object) = copy.as_object_mut() {
            object.remove("element_index");
            object.remove("element_token");
        }
        copy
    };
    let expected = normalized(first);
    found.iter().all(|node| normalized(node) == expected).then_some(first)
}

fn displayed_plugin_path(root: &Value) -> Option<PathBuf> {
    let nodes = root["elements"].as_array()?;
    let body = unique(nodes, |n| {
        n["role"] == "Text"
            && n["class_name"] == "QmayaLabel"
            && n["name"].as_str().is_some_and(|s| s.starts_with("警告:"))
    })?;
    let lines: Vec<_> = body["name"]
        .as_str()?
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let [warning, about, name, location, question, allow, deny] = lines.as_slice() else {
        return None;
    };
    if *warning != "警告: 正在尝试从不受信任的位置加载插件 dcc_mcp_maya_plugin.py。"
        || *about != "关于此插件:"
        || *name != "名称: dcc_mcp_maya_plugin.py"
        || *question != "您要执行什么操作？"
        || *allow != "选择“允许”将加载插件。"
        || *deny != "选择“拒绝”将阻止加载插件。"
    {
        return None;
    }
    let path = PathBuf::from(location.strip_prefix("位置: ")?).join(PLUGIN);
    path.is_absolute().then_some(path)
}

fn proof<'a>(root: &'a Value, pid: u32, hwnd: u64, path: &Path) -> Option<&'a Value> {
    if root["backend"] != "windows_uia"
        || root["degraded"] != false
        || root["accessibility_available"] != true
    {
        return None;
    }
    let nodes = root["elements"].as_array()?;
    if nodes.iter().any(|n| {
        n["process_id"] != pid
            && !(n["process_id"] == 0
                && matches!(n["role"].as_str(), Some("Group" | "Document")))
    }) {
        return None;
    }
    unique(nodes, |n| {
        n["role"] == "Window"
            && n["name"] == TITLE
            && n["class_name"] == "QDialog"
            && n["native_window_handle"] == hwnd
    })?;
    let displayed = displayed_plugin_path(root)?;
    if displayed != path {
        return None;
    }
    let checkbox = unique(nodes, |n| {
        n["role"] == "CheckBox"
            && n["name"] == "应用于此位置中的所有插件"
            && n["class_name"] == "QmayaCheckBox"
    })?;
    if checkbox["checked"] != false || checkbox["offscreen"] != false
    {
        return None;
    }
    unique(nodes, |n| n["role"] == "Button" && n["name"] == "允许").filter(|n| {
        n["class_name"] == "QPushButton"
            && n["enabled"] == true
            && n["offscreen"] == false
            && n["policy_tier"] == "action_confirmation"
            && n["policy_category"] == "plugin_trust"
            && n["invoke_pattern_available"] == true
            && n["element_token"].as_str().is_some_and(|s| !s.is_empty())
    })
}

pub(super) struct Approval {
    pin: MayaPluginPin,
    _file: File,
}

impl Approval {
    pub(super) fn describe(&self, value: &mut Value) {
        value["confirmation_kind"] = json!("maya_plugin_trust");
        value["confirmation_options"] = json!(["allow_once", "allow_and_save", "deny"]);
        value["maya_plugin_pin"] = json!(self.pin);
    }

    pub(super) fn guidance(&self) -> Value {
        let mut guidance = json!({
            "next_action": "ask_user",
            "message": "Show the exact Maya executable, plug-in path and SHA-256. Ask whether to allow this load and whether to remember this exact file. Without explicit consent, do not load or save. Never select directory-wide trust.",
            "requires_fresh_observation": true,
        });
        self.describe(&mut guidance);
        guidance
    }
}

fn require_click(action: &HostAction) -> Result<(), HostError> {
    let expected: HostAction = serde_json::from_value(json!({
        "action":"click", "input_kind":"semantic", "intent":action.intent,
        "delivery_mode":"background", "element_index":action.element_index,
        "element_token":action.element_token,
    }))
    .map_err(|_| declined())?;
    if action.element_token.as_deref().is_none_or(str::is_empty) || json!(expected) != json!(action)
    {
        return Err(declined());
    }
    Ok(())
}

pub(super) fn bind(
    host: &HostSession,
    action: &HostAction,
    state_id: Option<&str>,
) -> Result<Approval, HostError> {
    require_click(action)?;
    let root = host
        .latest_accessibility_root
        .as_ref()
        .ok_or_else(declined)?;
    let observed = host.session.latest_observation().ok_or_else(declined)?;
    if host.task_authorization.is_none()
        || host.observation_mode != TaskObservationMode::Semantic
        || state_id.is_none()
        || host.latest_accessibility_state_id.as_deref() != state_id
        || observed.process_id != host.target_process_id
        || observed.window_handle != host.target_window_handle
        || observed.window_title != TITLE
    {
        return Err(declined());
    }
    let path = displayed_plugin_path(root).ok_or_else(declined)?;
    let button =
        proof(root, observed.process_id, observed.window_handle, &path).ok_or_else(declined)?;
    if action.semantic_element(root) != Some(button) {
        return Err(declined());
    }
    let (pin, file) = open_verified(&executable(observed.process_id)?, &path)?;
    Ok(Approval { pin, _file: file })
}

pub(super) async fn refresh(
    host: &mut HostSession,
    action: &mut HostAction,
    approval: &Approval,
) -> Result<String, HostError> {
    let previous_lease = host.remote_lease.clone();
    let snapshot = host.session.accessibility_snapshot(64, 10).await;
    let root = host.finish_observation_sensitive_attempt(snapshot)?;
    let rebound = recheck(host, &root, action, &approval.pin);
    let id = rebound.inspect_err(|_| host.invalidate_observations())?;
    host.latest_observation_id = Some(id.clone());
    host.latest_accessibility_state_id = Some(id.clone());
    host.latest_accessibility_root = Some(root);
    host.remote_lease = previous_lease.map(|mut lease| {
        lease.observation_id.clone_from(&id);
        lease
    });
    Ok(id)
}

fn recheck(
    host: &HostSession,
    root: &Value,
    action: &mut HostAction,
    approved: &MayaPluginPin,
) -> Result<String, HostError> {
    let obs = host.session.latest_observation().ok_or_else(declined)?;
    if obs.process_id != host.target_process_id
        || obs.window_handle != host.target_window_handle
        || obs.window_title != TITLE
    {
        return Err(declined());
    }
    let target = proof(
        root,
        obs.process_id,
        obs.window_handle,
        &approved.plugin_file,
    )
    .ok_or_else(declined)?;
    let (current, _) = open_verified(&executable(obs.process_id)?, &approved.plugin_file)?;
    if !approved.matches(&current) {
        return Err(declined());
    }
    action.element_index = target["element_index"]
        .as_u64()
        .and_then(|idx| u32::try_from(idx).ok());
    action.element_token = Some(
        target["element_token"]
            .as_str()
            .ok_or_else(declined)?
            .to_owned(),
    );
    Ok(obs.observation_id.clone())
}

#[cfg(test)]
mod tests;
