//! The caller side of remote thread dispatch: `thread.launch`, `task.create`, `origin.report`, `thread.unwatch`,
//! the artifact pulls and pushes, and send, wait, stop, interrupt, organize, resend and read for a thread on another
//! machine. The peer side, the dispatch state and the completion watchers are goat2-host-core's
//! `mcp::remote_dispatch`, re-exported here so both halves keep one path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use goat2_contracts::limits::{BLOB_THRESHOLD_BYTES, CARD_TITLE_MAX_CHARS};
use goat2_contracts::text::clamp_chars;
use goat2_contracts::{
    BotWorkKindKnown, EngineConfig, InputMode, InputSource, LaunchLineage, LaunchLineageKind,
    LaunchLineageVia, LogEvent, ModelSelection, ProjectId, ProjectText, RunId, RuntimeMode,
    StartMode, ThreadCard, ThreadId, ThreadKind, ThreadStartMcpIsolation, ThreadStatus,
    WorkspaceStrategy,
};
use goat2_host_peer::access::PeerAccess;
use goat2_host_peer::peer::{Peer, PeerCapability};
use goat2_host_ports::mcp::remote_dispatch::thread_frames::{encode_ui_reply, ui_reply_surface};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

use crate::api::{
    Caller, ErrorCode, OriginReportArgs, OriginReportStatus, ReportDeliveryMode, SurfaceResult,
    TaskCreateArgs, ThreadLaunchArgs, ThreadListArgs, ThreadReadArgs, ThreadSendArgs,
    ThreadStartMcpInput, ThreadStartMcpTarget, ThreadWaitArgs, WsHost,
};
use crate::bot::models::unoffered_model;
use crate::core::Host;
use crate::core::actor::{InputAck, Msg, NewInput};
use crate::core::commands::{NewThread, create_thread_with_workspace, start_runtime_mode};
use crate::util::{new_id, now_rfc3339};

use completion_gate::{
    CompletionGate, completion_delivered, completion_wakes, is_terminal_report,
    wakes_without_delivery,
};
pub use goat2_host_core::mcp::remote_dispatch::*;

pub(crate) mod local_depth;

/// Bounded WebSocket close timeout so a stalled peer never hangs refusal or teardown cleanup.
pub(crate) const PEER_RPC_CLOSE_TIMEOUT: Duration = Duration::from_millis(500);

/// Local helper methods on [`PeerRpcClient`] shared across remote dispatch modules.
pub(crate) trait PeerRpcClientExt {
    fn close_bounded(&mut self) -> impl std::future::Future<Output = ()> + Send + '_;
}

impl PeerRpcClientExt for PeerRpcClient {
    async fn close_bounded(&mut self) {
        let _ = tokio::time::timeout(PEER_RPC_CLOSE_TIMEOUT, self.socket.close(None)).await;
    }
}

pub(super) fn remote_outdated(message: impl Into<String>) -> SurfaceResult {
    SurfaceResult::err(
        ErrorCode::FailedPrecondition,
        "remote_outdated",
        message,
        false,
    )
}

pub(super) fn unknown_outcome_err(reason: &str, message: impl Into<String>) -> SurfaceResult {
    SurfaceResult::err(ErrorCode::UnknownOutcome, reason, message, false)
}

/// Opens and handshakes a `/mesh/rpc` stream to `peer_host`, closing boundedly and returning
/// `remote_outdated` unsent when `supports(&client)` is false.
pub(super) async fn open_capable_peer_rpc(
    host: &Host,
    peer_host: &str,
    supports: impl FnOnce(&PeerRpcClient) -> bool,
    outdated_message: impl FnOnce(&str) -> String,
) -> Result<PeerRpcClient, SurfaceResult> {
    let mut client =
        open_and_handshake_peer_rpc(host.mesh_state().remote_dispatch(), peer_host).await?;
    if !supports(&client) {
        let message = outdated_message(&client.peer_name);
        client.close_bounded().await;
        return Err(remote_outdated(message));
    }
    Ok(client)
}

/// Caller recheck and brain-stamp policy applied immediately before sending a peer RPC.
pub(super) enum PeerRpcAuth<'a> {
    Read,
    WriteUnmoded,
    WriteMode(&'a RuntimeMode),
}

/// Runs post-handshake caller recheck (for moded writes) and stamps `client` right before sending.
pub(super) async fn stamp_peer_rpc(
    host: &Host,
    caller: &Caller,
    client: &mut PeerRpcClient,
    auth: PeerRpcAuth<'_>,
) -> Result<(), SurfaceResult> {
    let stamp = match auth {
        PeerRpcAuth::Read => Ok(BrainStamp::NotGated),
        PeerRpcAuth::WriteUnmoded => caller_brain_stamp(host, caller),
        PeerRpcAuth::WriteMode(mode) => {
            match remote_queue::recheck_caller(host, caller, mode).await {
                Ok(()) => caller_brain_stamp(host, caller),
                Err(err) => Err(err),
            }
        }
    };
    match stamp {
        Ok(stamp) => client.stamp(stamp).await,
        Err(err) => {
            client.close_bounded().await;
            Err(err)
        }
    }
}

/// Pre-dial mode and Plan-mode policy for [`dispatch_stamped_peer_rpc`].
pub(super) enum PeerRpcMode {
    Read,
    WriteUnmoded,
    WriteModed { plan_changes: Option<&'static str> },
}

/// Distinguishes pre-send refusals (nothing reached the peer) from post-send results.
pub(super) enum StampedPeerRpcOutcome {
    NotSent(SurfaceResult),
    Sent(Result<(PeerRpcResponse, String, String), SurfaceResult>),
}

impl StampedPeerRpcOutcome {
    #[allow(clippy::result_large_err)] // reason: SurfaceResult is the MCP handlers' answer type
    pub(super) fn into_result(self) -> Result<(PeerRpcResponse, String, String), SurfaceResult> {
        match self {
            Self::NotSent(err) => Err(err),
            Self::Sent(res) => res,
        }
    }

    pub(super) fn finish_with_host(self) -> SurfaceResult {
        finish_peer_rpc_with_host(self.into_result())
    }
}

/// Runs the C4 peer-RPC caller lifecycle in exact fence order:
/// `verify_caller_active` (drops `fence_lock` before I/O) -> ceiling/plan check -> handshake +
/// capability check -> `prepare` (optional capability fence) -> `recheck_caller` +
/// `caller_brain_stamp` immediately before `send_peer_rpc_releasing`.
pub(super) async fn dispatch_stamped_peer_rpc<F, Fut>(
    host: &Host,
    caller: &Caller,
    peer_host: &str,
    supports: impl FnOnce(&PeerRpcClient) -> bool,
    outdated_message: impl FnOnce(&str) -> String,
    mode: PeerRpcMode,
    prepare: F,
) -> StampedPeerRpcOutcome
where
    F: FnOnce(&mut PeerRpcClient, Option<RuntimeMode>) -> Fut,
    Fut: std::future::Future<
            Output = Result<
                (PeerRpcBody, Option<tokio::sync::OwnedRwLockReadGuard<()>>),
                SurfaceResult,
            >,
        >,
{
    if let Err(err) = verify_caller_active(host, caller).await {
        return StampedPeerRpcOutcome::NotSent(err);
    }
    let caller_runtime_mode = match mode {
        PeerRpcMode::Read | PeerRpcMode::WriteUnmoded => None,
        PeerRpcMode::WriteModed { plan_changes } => {
            let ceiling = match remote_send_ceiling(host, caller) {
                Ok(mode) => mode,
                Err(err) => return StampedPeerRpcOutcome::NotSent(err),
            };
            if let Some(changes) = plan_changes
                && host.is_caller_in_plan_mode(caller)
            {
                return StampedPeerRpcOutcome::NotSent(SurfaceResult::err(
                    ErrorCode::FailedPrecondition,
                    "plan_mode",
                    format!("Plan mode cannot change {changes}; nothing was sent."),
                    false,
                ));
            }
            Some(ceiling)
        }
    };
    let mut client = match open_capable_peer_rpc(host, peer_host, supports, outdated_message).await
    {
        Ok(client) => client,
        Err(err) => return StampedPeerRpcOutcome::NotSent(err),
    };
    let (body, capability_fence) = match prepare(&mut client, caller_runtime_mode.clone()).await {
        Ok(prepared) => prepared,
        Err(err) => {
            client.close_bounded().await;
            return StampedPeerRpcOutcome::NotSent(err);
        }
    };
    let auth = match (&mode, &caller_runtime_mode) {
        (PeerRpcMode::Read, _) => PeerRpcAuth::Read,
        (PeerRpcMode::WriteUnmoded, _) => PeerRpcAuth::WriteUnmoded,
        (_, Some(mode)) => PeerRpcAuth::WriteMode(mode),
        (_, None) => unreachable!("moded write captures ceiling"),
    };
    if let Err(err) = stamp_peer_rpc(host, caller, &mut client, auth).await {
        drop(capability_fence);
        return StampedPeerRpcOutcome::NotSent(err);
    }
    StampedPeerRpcOutcome::Sent(send_peer_rpc_releasing(client, body, capability_fence).await)
}

fn reserve_launch_key(host: &Host, key: Option<&str>, fingerprint: &str) -> Option<SurfaceResult> {
    if let Some(key) = key {
        let mut guard = host
            .mesh_state()
            .remote_dispatch()
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !guard.persisted.launch_receipts.contains_key(key) {
            guard.persisted.launch_receipts.insert(
                key.to_owned(),
                LaunchReceipt {
                    fingerprint: fingerprint.to_owned(),
                    response: json!({ "pending": true }),
                    attachments: None,
                },
            );
            if let Err(error) = host
                .mesh_state()
                .remote_dispatch()
                .persist_checked(&guard.persisted)
            {
                guard.persisted.launch_receipts.remove(key);
                tracing::warn!(target: "goat2_host_core::mcp::remote_dispatch", %error, "keyed launch not recorded");
                return Some(SurfaceResult::err(
                    ErrorCode::Unavailable,
                    "not_available",
                    "This machine could not record the launch, so nothing was made; try again.",
                    true,
                ));
            }
        }
    }
    None
}

mod thread_launch;
pub use thread_launch::*;

mod task_create;
pub use task_create::*;

mod remote_launch;
use remote_launch::*;

mod remote_control;
pub use remote_control::*;

mod remote_task_cancel;
pub use remote_task_cancel::*;

mod remote_read;
pub use remote_read::*;

mod external_mailbox_watch;
pub use external_mailbox_watch::*;

mod origin_report;
pub use origin_report::*;

mod unwatch;
pub use unwatch::thread_unwatch;

pub mod artifact_transfer;

// The owner side: what this machine does for an authenticated peer. goat2-host-core reaches it through
// [goat2_host_core::core::PeerToolSurface::peer_rpc].
mod peer_entry;
pub use peer_entry::*;

mod peer_dispatch;
pub use peer_dispatch::handle_peer_rpc_body;

mod peer_auth;
pub use peer_auth::*;

mod peer_ui_owner;
use peer_ui_owner::*;

mod board_rpc;

mod decisions_owner;
use decisions_owner::*;

mod peer_launch;
pub use peer_launch::*;

mod peer_send;
use peer_send::*;

mod peer_thread_ops;
use peer_thread_ops::*;

mod provider_secret;

mod deliver_report;
pub use deliver_report::handle_deliver_origin_report;

mod remote_diagnostics;
use remote_diagnostics::handle_remote_diagnostics;
pub use remote_diagnostics::host_diagnostics_remote;

pub mod remote_queue;
use remote_queue::{handle_remote_projects, handle_remote_queue};
pub use remote_queue::{project_remote, queue_remote};

mod remote_surface;
pub use remote_surface::{handle_remote_surface, surface_with_host};

// Tests of goat2-host-core's remote dispatch that call McpHost on a whole Host.
#[cfg(test)]
mod agent_files_tests;
#[cfg(test)]
mod brain_tests;
#[cfg(test)]
mod cancel_pending_start_tests;
#[cfg(test)]
mod inbox_tests;
#[cfg(test)]
mod launch_recovery_tests;
#[cfg(test)]
mod options_tests;
#[cfg(test)]
mod peer_send_tests;
#[cfg(test)]
mod remote_diagnostics_tests;
#[cfg(test)]
mod repo_map_surface_tests;
#[cfg(test)]
mod security_tests;
#[cfg(test)]
mod surface_tests;
#[cfg(test)]
mod symmetry_tests;
#[cfg(test)]
mod unwatch_tests;
