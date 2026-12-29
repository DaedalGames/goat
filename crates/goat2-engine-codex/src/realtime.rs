//! Official `codex app-server` WebRTC V3 realtime bridge (BYOS).
//!
//! Communicates exclusively over the official `codex app-server` JSON-RPC 2.0
//! stdio protocol (`schema/codex-0.180.0/v2/ThreadRealtime*.json`). GOAT never
//! reads, forwards, or proxies consumer OAuth tokens; `codex app-server` owns
//! its own official session authentication and returns only the WebRTC SDP
//! answer and realtime notifications.

mod bridge;
pub(crate) mod items;
mod protocol;
mod turns;

use crate::protocol::methods;
use crate::protocol::server::Notification;
#[cfg(test)]
use {
    crate::transport::{CallError, Connection, Inbound},
    serde_json::{Value, json},
    std::time::Duration,
};

pub use bridge::{
    CodexRealtimeBridge, CodexRealtimeError, CodexRealtimeHandshake, CodexRealtimeStartRequest,
    clamp_initial_items, is_sideband_unavailable, locked_down_ephemeral_thread_params,
    realtime_launch,
};
pub(crate) use protocol::parse_realtime_notification;
pub use protocol::{
    ConversationTextRole, DEFAULT_SDP_HANDSHAKE_TIMEOUT, MAX_REALTIME_INITIAL_ESTIMATED_TOKENS,
    MAX_REALTIME_INITIAL_ITEMS, RealtimeConversationVersion, RealtimeNotification,
    RealtimeOutputModality, RealtimeVoicesList, ThreadRealtimeAppendAudioParams,
    ThreadRealtimeAppendTextParams, ThreadRealtimeAudioChunk, ThreadRealtimeInitialItem,
    ThreadRealtimeListVoicesParams, ThreadRealtimeListVoicesResponse, ThreadRealtimeStartParams,
    ThreadRealtimeStartTransport, ThreadRealtimeStopParams,
};
pub use turns::{DelegatedTurn, TurnFault};

#[cfg(test)]
mod items_tests;
#[cfg(test)]
mod tests;
