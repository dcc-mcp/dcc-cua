//! A successful field edit is not a persisted application state. This is output
//! metadata only: no extra read, save, retry, host method or input permission.
use serde_json::{Value, json};

pub(super) fn annotate(host: &mut Value, method: &str, params: &Value) {
    let field_readback = match method {
        "execute_action"
            if host["type"] == "action_completed"
                && host["success"] == true
                && host["status"] == "succeeded"
                && params["action"]["input_kind"] == "semantic"
                && params["action"].get("secret_handle").is_none()
                && matches!(
                    params["action"]["action"].as_str(),
                    Some("set_text" | "set_value")
                ) =>
        {
            // A post-action snapshot or native delivery acknowledgement alone
            // does not compare the bound field to this request.
            "unavailable"
        }
        "browser_extension_call"
            if params["method"] == "type"
                && host["type"] == "browser_extension_result"
                && host["method"] == "type"
                && params["provider_id"].is_string()
                && host["provider_id"] == params["provider_id"]
                && params["expected_origin"].is_string()
                && host["origin"] == params["expected_origin"]
                && host["result"]["action_attempted"] == true
                && host["result"]["dom_event_dispatched"] == true
                && host["result"]["physical_input_sent"] == false
                && host["result"]["effect"] == "unverified"
                && host["result"]["fresh_observation_required"] == true =>
        {
            match host["result"]["field_readback"].as_str() {
                Some("matched") => "matched",
                Some("mismatched") => "mismatched",
                // Includes old extensions and any malformed/unsolicited text.
                _ => "unavailable",
            }
        }
        _ => return,
    };
    host["form_edit"] = json!({
        "field_readback": field_readback,
        "persistence": "unverified",
        "automatic_retry": false,
    });
}
