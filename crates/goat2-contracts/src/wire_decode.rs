//! One compiled decoder per wire type.
//!
//! Prototype for the goat2-host size work (docs/design/devlog/2026-12-27-json-code-size.md). serde code is generic, so
//! every crate that calls serde_json::from_str::<HostFrame> compiles the whole frame tree again, and an async body
//! that does it is compiled again in every crate that awaits it. These functions are not generic: the tree is compiled
//! here once and callers link to it. They call the same derives, so what is accepted and refused does not change.

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{ClientFrame, CommandError, CommandValue, HostFrame, MachineRef, MeshHello};

#[inline(never)]
pub fn host_frame_from_str(text: &str) -> serde_json::Result<HostFrame> {
    serde_json::from_str(text)
}

#[inline(never)]
pub fn host_frame_from_value(value: Value) -> serde_json::Result<HostFrame> {
    serde_json::from_value(value)
}

#[inline(never)]
pub fn client_frame_from_str(text: &str) -> serde_json::Result<ClientFrame> {
    serde_json::from_str(text)
}

#[inline(never)]
pub fn client_frame_from_value(value: Value) -> serde_json::Result<ClientFrame> {
    serde_json::from_value(value)
}

#[inline(never)]
pub fn command_value_from_value(value: Value) -> serde_json::Result<CommandValue> {
    serde_json::from_value(value)
}

/// The {"Ok": value} / {"Err": error} form peers answer with (goat2-host-api CommandReply).
#[inline(never)]
pub fn command_reply_from_value(
    value: Value,
) -> serde_json::Result<Result<CommandValue, CommandError>> {
    serde_json::from_value(value)
}

/// [command_reply_from_value] for a stored receipt's text.
#[inline(never)]
pub fn command_reply_from_str(
    text: &str,
) -> serde_json::Result<Result<CommandValue, CommandError>> {
    serde_json::from_str(text)
}

/// [command_value_from_value] through the HostFrame decoder, so no second copy of the CommandValue tree is compiled
/// for a serde_json::Value input.
#[inline(never)]
pub fn command_value_via_frame(value: Value) -> serde_json::Result<CommandValue> {
    use serde::de::Error;
    if value.is_null() {
        return Err(Error::custom(
            "invalid type: null, expected struct CommandValue",
        ));
    }
    let mut frame = Map::new();
    frame.insert("type".into(), Value::String("command_result".into()));
    frame.insert("reqId".into(), Value::String(String::new()));
    frame.insert("ok".into(), Value::Bool(true));
    frame.insert("value".into(), value);
    match host_frame_from_value(Value::Object(frame))? {
        HostFrame::CommandResult {
            value: Some(value), ..
        } => Ok(value),
        _ => Err(Error::custom("invalid command value")),
    }
}

/// [command_reply_from_value] through [command_value_via_frame].
#[inline(never)]
pub fn command_reply_via_frame(
    value: Value,
) -> serde_json::Result<Result<CommandValue, CommandError>> {
    let reply: Result<Value, CommandError> = serde_json::from_value(value)?;
    reply.map(command_value_via_frame).transpose_ok()
}

trait TransposeOk<T, E, D> {
    fn transpose_ok(self) -> Result<Result<T, E>, D>;
}
impl<T, E, D> TransposeOk<T, E, D> for Result<Result<T, D>, E> {
    fn transpose_ok(self) -> Result<Result<T, E>, D> {
        match self {
            Ok(Ok(v)) => Ok(Ok(v)),
            Ok(Err(e)) => Err(e),
            Err(e) => Ok(Err(e)),
        }
    }
}

/// The time of a host ping, or None for any other text. Decodes only that variant.
#[inline(never)]
pub fn host_ping_at(text: &str) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Probe {
        Ping {
            at: String,
        },
        #[serde(other)]
        Other,
    }
    match serde_json::from_str(text) {
        Ok(Probe::Ping { at }) => Some(at),
        _ => None,
    }
}

/// Whether text is a client pong. Decodes only that variant.
#[inline(never)]
pub fn is_client_pong(text: &str) -> bool {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Probe {
        Pong {
            #[serde(rename = "at")]
            _at: String,
        },
        #[serde(other)]
        Other,
    }
    matches!(serde_json::from_str(text), Ok(Probe::Pong { .. }))
}

/// A mesh_hello frame, or None for any other text. Decodes only that variant.
#[inline(never)]
pub fn mesh_hello(text: &str) -> Option<(MeshHello, MachineRef)> {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Probe {
        MeshHello {
            hello: MeshHello,
            machine: MachineRef,
        },
        #[serde(other)]
        Other,
    }
    match serde_json::from_str(text) {
        Ok(Probe::MeshHello { hello, machine }) => Some((hello, machine)),
        _ => None,
    }
}
#[inline(never)]
pub fn hf_ts(value: &HostFrame) -> serde_json::Result<String> {
    serde_json::to_string(value)
}

#[inline(never)]
pub fn hf_tv(value: &HostFrame) -> serde_json::Result<Value> {
    serde_json::to_value(value)
}

#[inline(never)]
pub fn cv_ts(value: &CommandValue) -> serde_json::Result<String> {
    serde_json::to_string(value)
}

#[inline(never)]
pub fn cv_tv(value: &CommandValue) -> serde_json::Result<Value> {
    serde_json::to_value(value)
}

#[inline(never)]
pub fn cf_ts(value: &ClientFrame) -> serde_json::Result<String> {
    serde_json::to_string(value)
}

#[inline(never)]
pub fn cf_tv(value: &ClientFrame) -> serde_json::Result<Value> {
    serde_json::to_value(value)
}
