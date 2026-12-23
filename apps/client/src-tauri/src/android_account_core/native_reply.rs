//! Typed account replies and structured projection replies share the native
//! transport, but only credential/QR commands may consume opaque text.
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{AccountError, Result};

#[derive(Deserialize)]
pub(crate) struct NativeReply {
    #[serde(flatten)]
    pub(crate) other: Map<String, Value>,
    pub(crate) error: Option<String>,
    value: Option<Value>,
    pub(crate) device_name: Option<String>,
    pub(crate) status: Option<u16>,
    pub(crate) body: Option<String>,
    pub(crate) retry_after: Option<u64>,
}

impl NativeReply {
    pub(crate) fn take_text(&mut self) -> Result<Option<String>> {
        match self.value.take() {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            _ => Err(AccountError::UNEXPECTED),
        }
    }

    pub(crate) fn into_projection(mut self) -> Value {
        // "value" is the structured native cache payload, not a vault
        // string. Preserve it together with every projection-specific field.
        if let Some(value) = self.value.take() {
            self.other.insert("value".into(), value);
        }
        Value::Object(self.other)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn structured_native_cache_payload_survives_transport() {
        let wire = json!({"value":{"items":[{"kind":"daily_mix","state":"ready"}]},"other":true});
        let reply: NativeReply = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(reply.into_projection(), wire);
        let empty: NativeReply = serde_json::from_value(json!({"value":null})).unwrap();
        assert!(empty.into_projection()["value"].is_null());
        let mut structured: NativeReply = serde_json::from_value(wire).unwrap();
        assert_eq!(structured.take_text(), Err(AccountError::UNEXPECTED));
    }

    #[test]
    fn credential_and_http_envelopes_remain_strict() {
        let mut reply: NativeReply = serde_json::from_value(json!({
            "value":"opaque","device_name":"fixture","status":200,"body":"{}",
            "retry_after":5,"error":"SERVICE_UNAVAILABLE"
        }))
        .unwrap();
        assert_eq!(reply.take_text().unwrap().as_deref(), Some("opaque"));
        assert_eq!(reply.device_name.as_deref(), Some("fixture"));
        assert_eq!(reply.status, Some(200));
        assert_eq!(reply.body.as_deref(), Some("{}"));
        assert_eq!(reply.retry_after, Some(5));
        assert_eq!(reply.error.as_deref(), Some("SERVICE_UNAVAILABLE"));
        assert_eq!(reply.take_text().unwrap(), None);
    }
}
