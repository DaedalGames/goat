//! The local MCP program of a level 2 app, as the hub sees it. goat2-host runs it on the shared stdio pool.

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarSpec {
    pub app_id: String,
    /// Another bundle is another program: the one before it ends first.
    pub bundle_id: String,
    pub command: String,
    pub args: Vec<String>,
    /// How long it may stand unused before it ends.
    pub idle_timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidecarError {
    /// It did not start, or ended before it answered.
    Unavailable(String),
    Timeout,
    /// The program's own JSON-RPC error.
    Refused(String),
}

/// Writes the program's files and answers their folder. It may block, and it is called only
/// for the first start of a bundle.
pub type Unpack = Box<dyn FnOnce() -> Result<PathBuf, SidecarError> + Send>;

#[async_trait]
pub trait SidecarRunner: Send + Sync {
    /// The running program, started when it does not run yet.
    async fn start(
        &self,
        spec: &SidecarSpec,
        unpack: Unpack,
    ) -> Result<Box<dyn Sidecar>, SidecarError>;
    /// Ends the program of an app and returns once it is gone.
    async fn stop(&self, app_id: &str);
    async fn stop_all(&self);
}

/// Keeps the program running for as long as it is held.
#[async_trait]
pub trait Sidecar: Send + Sync {
    async fn call(&self, tool: &str, args: Value) -> Result<Value, SidecarError>;
}
