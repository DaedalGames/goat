//! WebRTC V3 bridge over app-server JSON-RPC stdio. Codex owns authentication. GOAT receives SDP
//! answers and realtime notifications without handling consumer OAuth tokens.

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
