//! Validate the worker's native anchor table before converting UIA data into
//! agent-visible elements. The table itself never leaves the local adapter.
use super::{SnapshotState, normalize};
use crate::{UiaError, UiaSnapshotScope, UiaTarget};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Hash, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Host,
    Child,
    Popup,
    Menu,
    Webview,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Hash, Eq, PartialEq)]
pub(crate) struct Anchor {
    pid: u32,
    hwnd: u64,
    thread: u32,
    born: u64,
    kind: Kind,
}

fn invalid() -> UiaError {
    UiaError::InvalidTarget("Windows UIA snapshot ownership could not be verified".into())
}

struct Scope<'a> {
    anchors: HashMap<u64, Anchor>,
    mode: UiaSnapshotScope,
    order: Vec<Option<Anchor>>,
    reply: &'a Value,
    has_document: bool,
    has_focus: bool,
    selections: usize,
}

impl Scope<'_> {
    // A verified HWND alone is not proof of a header. Every exposed field
    // must come from a corresponding node in this very traversal.
    fn verify_header(&mut self, node: &Value, in_document: bool) -> Result<bool, UiaError> {
        let reply = self.reply;
        let sensitive = node["is_password"] == true || node["policy_category"] == "credential";
        let active = node["header_document"] == true;
        if active {
            if sensitive
                || self.has_document
                || node["control_type"] != "ControlType.Document"
                || node["scope_anchor"] != reply["document_anchor"]
                || node["name"].as_str().unwrap_or_default()
                    != reply["document_title"].as_str().unwrap_or_default()
                || node["value"] != reply["document_url"]
                || node["document_url_sha256"] != reply["document_url_sha256"]
            {
                return Err(invalid());
            }
            self.has_document = true;
        }
        if node["header_focus"] == true {
            let focus = &reply["focused_element"];
            if sensitive
                || self.has_focus
                || focus.as_object().is_none_or(|fields| fields.len() != 3)
                || node["focused"] != true
                || node["scope_anchor"] != reply["focus_anchor"]
                || node["runtime_id"] != reply["focus_runtime_id"]
                || node["control_type"] != focus["role"]
                || ["name", "automation_id"].iter().any(|&k| {
                    node[k].as_str().unwrap_or_default() != focus[k].as_str().unwrap_or_default()
                })
            {
                return Err(invalid());
            }
            self.has_focus = true;
        }
        if (in_document || active)
            && !sensitive
            && node["selected"] == true
            && node["name"].as_str().is_some_and(|s| !s.is_empty())
            && self.selections < 32
        {
            if reply["selected_elements"][self.selections] != node["name"] {
                return Err(invalid());
            }
            self.selections += 1;
        }
        Ok(in_document || active)
    }

    fn visit(
        &mut self,
        node: &Value,
        parent: Option<Anchor>,
        depth: usize,
        in_document: bool,
    ) -> Result<(), UiaError> {
        if depth > 42 {
            return Err(invalid());
        }
        let anchor = node["scope_anchor"]
            .as_u64()
            .and_then(|id| self.anchors.get(&id))
            .copied()
            .ok_or_else(invalid)?;
        let raw = node["native_window_handle"].as_i64().ok_or_else(invalid)?;
        let hwnd = if raw < 0 && raw >= i64::from(i32::MIN) {
            u64::from(raw as u32)
        } else {
            u64::try_from(raw).map_err(|_| invalid())?
        };
        let document = node["control_type"] == "ControlType.Document";
        if node["process_id"].as_u64() != Some(u64::from(anchor.pid))
            || (hwnd != 0 && hwnd != anchor.hwnd)
            || (hwnd == 0 && parent.is_some_and(|owner| owner != anchor))
            || (document && self.mode == UiaSnapshotScope::Chrome)
        {
            return Err(invalid());
        }
        if depth == 0 {
            let scoped_doc = document && self.mode == UiaSnapshotScope::Document;
            if !scoped_doc && (hwnd == 0 || !matches!(anchor.kind, Kind::Host | Kind::Menu)) {
                return Err(invalid());
            }
        }
        let in_document = self.verify_header(node, in_document)?;
        self.order.push(Some(anchor));
        if let Some(children) = node.get("children") {
            for child in children.as_array().ok_or_else(invalid)? {
                self.visit(child, Some(anchor), depth + 1, in_document)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn normalize_scoped(
    raw: &Value,
    target: UiaTarget,
    mode: UiaSnapshotScope,
    born: u64,
    thread: u32,
) -> Result<(Value, SnapshotState), UiaError> {
    if raw["snapshot_scope"] != mode.as_wire()
        || target.process_id == 0
        || target.window_handle == 0
    {
        return Err(invalid());
    }
    let mut scope = Scope {
        anchors: HashMap::new(),
        mode,
        order: Vec::new(),
        reply: raw,
        has_document: false,
        has_focus: false,
        selections: 0,
    };
    for entry in raw["scope_anchors"].as_array().ok_or_else(invalid)? {
        let a: Anchor = serde_json::from_value(entry.clone()).map_err(|_| invalid())?;
        let host = a.hwnd == target.window_handle;
        if a.pid == 0
            || a.hwnd == 0
            || a.thread == 0
            || a.born == 0
            || a.born < born
            || host != (a.kind == Kind::Host)
            || (a.pid != target.process_id) != (a.kind == Kind::Webview)
            || (a.pid == target.process_id && a.born != born)
            || (matches!(a.kind, Kind::Host | Kind::Menu) && a.thread != thread)
            || scope.anchors.insert(a.hwnd, a).is_some()
        {
            return Err(invalid());
        }
    }
    let host = *scope
        .anchors
        .get(&target.window_handle)
        .ok_or_else(invalid)?;
    for (key, proof) in [
        ("document_title", "document_anchor"),
        ("document_url", "document_anchor"),
        ("document_url_sha256", "document_anchor"),
        ("focused_element", "focus_anchor"),
        ("focus_runtime_id", "focus_anchor"),
    ] {
        if !raw[key].is_null()
            && !raw[proof]
                .as_u64()
                .is_some_and(|id| scope.anchors.contains_key(&id))
        {
            return Err(invalid());
        }
    }
    if !raw["document_url_sha256"].is_null()
        && (!raw["document_url"].is_string()
            || raw["document_url_sha256"]
                .as_str()
                .is_none_or(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit())))
    {
        return Err(invalid());
    }
    if (mode == UiaSnapshotScope::Chrome && !raw["document_anchor"].is_null())
        || (!raw["selected_elements"].is_null() && !raw["selected_elements"].is_array())
    {
        return Err(invalid());
    }
    if raw["selected_elements"]
        .as_array()
        .is_some_and(|selected| !selected.is_empty())
        && !raw["document_anchor"]
            .as_u64()
            .is_some_and(|id| scope.anchors.contains_key(&id))
    {
        return Err(invalid());
    }
    let root = &raw["root"];
    if root["runtime_id"] == "dcc:scope-root" {
        let children = root["children"].as_array().ok_or_else(invalid)?;
        if mode == UiaSnapshotScope::Document
            || children.len() < 2
            || root["name"] != "Document scope"
            || root["control_type"] != "ControlType.Group"
            || root.as_object().is_none_or(|map| map.len() != 5)
            || root["fallback_path"] != "scope"
        {
            return Err(invalid());
        }
        scope.order.push(None);
        scope.visit(&children[0], None, 0, false)?;
        for popup in &children[1..] {
            let a = popup["scope_anchor"]
                .as_u64()
                .and_then(|id| scope.anchors.get(&id))
                .ok_or_else(invalid)?;
            if !matches!(a.kind, Kind::Popup | Kind::Menu)
                || popup["native_window_handle"].as_i64() == Some(0)
            {
                return Err(invalid());
            }
            scope.visit(popup, None, 1, false)?;
        }
    } else {
        scope.visit(root, None, 0, false)?;
    }
    if scope.has_document != raw["document_anchor"].is_u64()
        || scope.has_focus != raw["focus_anchor"].is_u64()
        || scope.selections != raw["selected_elements"].as_array().map_or(0, Vec::len)
    {
        return Err(invalid());
    }
    let (mut view, mut state) = normalize(raw)?;
    if raw["ownership_filtered"] == true {
        state.filtered = true;
        view["ownership_filtered"] = true.into();
        view["truncated"] = true.into();
    }
    let elements = view["elements"].as_array_mut().ok_or_else(invalid)?;
    if elements.len() != scope.order.len() {
        return Err(invalid());
    }
    for (node, anchor) in elements.iter_mut().zip(&scope.order) {
        if anchor.is_none() {
            node["element_token"] = Value::Null;
            node["element_identity"] = Value::Null;
        } else if let Some(id) = node["element_identity"]
            .as_str()
            .filter(|id| !id.is_empty())
        {
            // Only a diff hint. Executable rebinding compares the full facts.
            let mut hash = DefaultHasher::new();
            (host, anchor, node["native_window_handle"].as_i64(), id).hash(&mut hash);
            node["element_identity"] = format!("uia-{:016x}", hash.finish()).into();
        }
    }
    state.owners = scope.order;
    state.scope = Some(mode);
    Ok((view, state))
}
