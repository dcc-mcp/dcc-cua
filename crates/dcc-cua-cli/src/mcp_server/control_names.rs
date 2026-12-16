//! Narrow an authorized accessibility response, never the Host's action evidence.
//! Selection is exact and non-exclusive: duplicate matches are evidence of ambiguity.

use std::collections::HashSet;

use serde_json::{Value, json};

const MAX_NAMES: usize = 32;
const MAX_CHARS: usize = 256;

pub(super) struct ControlNames<'a>(HashSet<&'a str>);

impl<'a> ControlNames<'a> {
    pub(super) fn parse(arguments: &'a Value) -> Result<Option<Self>, String> {
        if arguments.pointer("/params/control_names").is_some() {
            return Err("control_names belongs alongside method, outside native params".into());
        }
        let Some(raw) = arguments.get("control_names") else {
            return Ok(None);
        };
        if arguments["method"] != "accessibility_snapshot" || arguments["params"]["diff"] == true {
            return Err("control_names requires accessibility_snapshot without diff".into());
        }
        let names = raw
            .as_array()
            .filter(|items| (1..=MAX_NAMES).contains(&items.len()))
            .ok_or_else(|| format!("control_names must contain 1 to {MAX_NAMES} names"))?;
        let names = names
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|s| !s.trim().is_empty() && s.chars().count() <= MAX_CHARS)
                    .ok_or_else(|| {
                        format!(
                            "control_names requires nonblank strings up to {MAX_CHARS} characters"
                        )
                    })
            })
            .collect::<Result<_, _>>()?;
        Ok(Some(Self(names)))
    }

    pub(super) fn project(&self, body: &mut Value) -> Result<(), String> {
        if body["type"] == "error" || body["ok"] == false {
            return Ok(());
        }
        if body["type"] != "accessibility_snapshot" || body["root"].get("diff").is_some() {
            return Err("control_names requires a full accessibility response".into());
        }
        let root = body
            .get_mut("root")
            .and_then(Value::as_object_mut)
            .ok_or("control_names requires an accessibility root")?;
        let elements = root
            .get_mut("elements")
            .and_then(Value::as_array_mut)
            .ok_or("control_names requires accessibility elements")?;
        let total = elements.len();
        elements.retain(|e| e["name"].as_str().is_some_and(|name| self.0.contains(name)));
        let count = elements.len();
        // Do not leak all omitted controls via the duplicate text representation.
        root.remove("compact_text");
        root.insert("projection".into(), json!("control_names"));
        root.insert("full_node_count".into(), json!(total));
        root.insert("node_count".into(), json!(count));
        body["node_count"] = json!(count);
        Ok(())
    }
}
