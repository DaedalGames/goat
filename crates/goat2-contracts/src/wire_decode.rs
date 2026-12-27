//! One compiled decoder per wire type.
//!
//! serde code is generic, so every crate that calls serde_json::from_str::<HostFrame> compiles the whole frame tree again,
//! and an async body that does it is compiled again in every crate that awaits it. These functions are not generic: the
//! tree is compiled here once and callers link to it. They call the same derives, so what is accepted and refused does
//! not change (tests/wire_decode_equivalence.rs, docs/design/devlog/2026-12-27-json-code-size.md).
//!
//! Do not read a CommandValue through the HostFrame decoder to save its second copy: the buffer behind a serde tag also
//! takes a number as a variant index, so "kind": 0 would be accepted where a CommandValue refuses it today.

use serde::Deserialize;
use serde_json::Value;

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
