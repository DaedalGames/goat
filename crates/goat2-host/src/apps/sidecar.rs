//! Programs of level 2 apps on [SharedMcpStdioPool]: it starts a program with the first call, gives it no
//! secret and no `GOAT2_*` variable of the host, and ends it with its whole process group once nothing used
//! it for the time its manifest names.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use goat2_host_mcp::stdio_pool::{
    PooledStdioLease, SharedMcpStdioPool, StdioPoolConfig, StdioPoolError, StdioServerSpec,
    TrustPartition,
};
use goat2_host_ports::apps::sidecar::{Sidecar, SidecarError, SidecarRunner, SidecarSpec, Unpack};
use serde_json::{Value, json};
use tokio::sync::Mutex;

/// The MCP version offered in the handshake.
const PROTOCOL: &str = "2025-06-18";

/// The program of one bundle. The pool's idle time is one for the whole pool, so every app has its own.
#[derive(Clone)]
struct App {
    bundle_id: String,
    pool: SharedMcpStdioPool,
    start: Arc<Mutex<Start>>,
}

/// One start at a time: the handshake belongs to the run of the program that made it.
#[derive(Default)]
struct Start {
    /// How to start it, once its files are written.
    launch: Option<StdioServerSpec>,
    /// The run that finished the handshake.
    greeted: Option<u64>,
}

#[derive(Default)]
pub struct StdioSidecars {
    apps: Mutex<HashMap<String, App>>,
}

fn failed(error: StdioPoolError) -> SidecarError {
    match error {
        StdioPoolError::RequestTimedOut { .. } => SidecarError::Timeout,
        error => SidecarError::Unavailable(error.to_string()),
    }
}

/// The `result` of an answer, or the program's error.
fn result(mut answer: Value) -> Result<Value, SidecarError> {
    match answer.get("error") {
        Some(error) => {
            let message = error["message"].as_str().unwrap_or("no message");
            Err(SidecarError::Refused(message.to_owned()))
        }
        None => Ok(answer["result"].take()),
    }
}

async fn request(
    lease: &PooledStdioLease,
    method: &str,
    params: Value,
) -> Result<Value, SidecarError> {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    result(lease.forward_jsonrpc(message).await.map_err(failed)?)
}

impl App {
    fn new(spec: &SidecarSpec) -> Result<Self, SidecarError> {
        let config = StdioPoolConfig {
            idle_ttl: spec.idle_timeout,
            request_timeout: Duration::from_secs(60),
            max_pooled_servers: 1,
            ..StdioPoolConfig::default()
        };
        Ok(Self {
            bundle_id: spec.bundle_id.clone(),
            pool: SharedMcpStdioPool::new(config).map_err(failed)?,
            start: Arc::default(),
        })
    }

    /// The running program after its handshake. A program that ended starts again here.
    async fn lease(
        &self,
        spec: &SidecarSpec,
        unpack: Unpack,
    ) -> Result<PooledStdioLease, SidecarError> {
        let mut start = self.start.lock().await;
        let launch = match &start.launch {
            Some(launch) => launch.clone(),
            None => {
                let unpacked = tokio::task::spawn_blocking(move || unpack()).await;
                let stopped = |_| SidecarError::Unavailable("its files were not written".into());
                let launch = StdioServerSpec {
                    server_name: spec.app_id.clone(),
                    command: spec.command.clone(),
                    args: spec.args.clone(),
                    cwd: unpacked.map_err(stopped)??,
                    env: Default::default(),
                    env_secret_refs: Default::default(),
                    secret_spawn_context: None,
                    trust_partition: TrustPartition::new("goat-app", &spec.app_id, "none"),
                    inherit_minimal_env: true,
                };
                start.launch.insert(launch).clone()
            }
        };
        let lease = self.pool.acquire(launch).await.map_err(failed)?;
        let run = lease.generation();
        if start.greeted != Some(run) {
            let hello = json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": { "name": "goat", "version": goat2_host_kit::build_info::version() },
            });
            request(&lease, "initialize", hello).await?;
            let ready = lease.notify("notifications/initialized", json!({}));
            ready.await.map_err(failed)?;
            start.greeted = Some(run);
        }
        Ok(lease)
    }
}

struct Running(PooledStdioLease);

#[async_trait]
impl Sidecar for Running {
    async fn call(&self, tool: &str, args: Value) -> Result<Value, SidecarError> {
        request(
            &self.0,
            "tools/call",
            json!({ "name": tool, "arguments": args }),
        )
        .await
    }
}

#[async_trait]
impl SidecarRunner for StdioSidecars {
    async fn start(
        &self,
        spec: &SidecarSpec,
        unpack: Unpack,
    ) -> Result<Box<dyn Sidecar>, SidecarError> {
        let app = {
            let mut apps = self.apps.lock().await;
            match apps.get(&spec.app_id) {
                Some(app) if app.bundle_id == spec.bundle_id => app.clone(),
                old => {
                    if let Some(old) = old {
                        old.pool.shutdown().await;
                    }
                    let app = App::new(spec)?;
                    apps.insert(spec.app_id.clone(), app.clone());
                    app
                }
            }
        };
        Ok(Box::new(Running(app.lease(spec, unpack).await?)))
    }

    async fn stop(&self, app_id: &str) {
        let app = self.apps.lock().await.remove(app_id);
        if let Some(app) = app {
            app.pool.shutdown().await;
        }
    }

    async fn stop_all(&self) {
        let apps = std::mem::take(&mut *self.apps.lock().await);
        futures_util::future::join_all(apps.values().map(|app| app.pool.shutdown())).await;
    }
}
