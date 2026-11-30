//! Adapt the public tool-call envelope at the stdio boundary.
use super::rpc_error;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Framing {
    Mcp,
    Terminal,
}

impl Framing {
    pub(super) fn decode(self, mut request: Value) -> Result<Value, Value> {
        if self == Self::Mcp {
            return Ok(request);
        }
        let Some(fields) = request.as_object_mut() else {
            return Err(rpc_error(
                Value::Null,
                -32600,
                "Expected one terminal tool call",
            ));
        };
        let id = fields.remove("id").unwrap_or(Value::Null);
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Err(rpc_error(
                Value::Null,
                -32600,
                "Expected a string or integer id",
            ));
        }
        if fields.len() != 2
            || !fields.get("name").is_some_and(Value::is_string)
            || !fields.get("arguments").is_some_and(Value::is_object)
        {
            return Err(rpc_error(
                id,
                -32600,
                "Expected id, name and object arguments",
            ));
        }
        Ok(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":request}))
    }

    pub(super) fn encode(self, mut response: Value) -> Value {
        if self == Self::Terminal
            && let Some(fields) = response.as_object_mut()
        {
            fields.remove("jsonrpc");
        }
        response
    }
}
