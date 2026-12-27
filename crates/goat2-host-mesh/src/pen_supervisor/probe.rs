use super::*;
use crate::pen_node::{self, NodeAnswer};
use goat2_mesh::pen::PenImpl;

/// Default [`HealthProbe`] that connects to the local Pen node's control socket (its socket work lives in
/// crate::pen_node: the default path's status request, and the `GOAT_PEN_IMPL=rust` check).
#[derive(Debug, Clone)]
pub struct ControlSocketProbe {
    node: PenNode,
    timeout: Duration,
    implementation: PenImpl,
}

impl ControlSocketProbe {
    pub fn new(node: PenNode, timeout: Duration) -> Self {
        let implementation = goat2_mesh::pen::impl_selection().requested;
        Self {
            node,
            timeout,
            implementation,
        }
    }

    pub fn from_config(config: &SupervisorConfig) -> Self {
        let node = PenNode {
            dir: config.pen_home.clone(),
            channel: config.channel,
        };
        Self {
            node,
            timeout: config.health_probe_timeout,
            implementation: config.pen_impl,
        }
    }

    /// Any status on the default path (as before the switch); only a Rust daemon that passed the check with `rust`.
    pub(super) async fn query_status(&self) -> Result<ExternalPenStatus, String> {
        match pen_node::probe_node(&self.node, self.implementation, self.timeout).await {
            NodeAnswer::Rust(s) => Ok(s),
            NodeAnswer::Go(s) if self.implementation == PenImpl::Go => Ok(s),
            NodeAnswer::Go(_) => Err(goat2_mesh::pen::IMPL_MISMATCH_GO.into()),
            NodeAnswer::Absent(e) | NodeAnswer::Unverified(e) => Err(e),
        }
    }
}

impl HealthProbe for ControlSocketProbe {
    fn check(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.query_status().await.map(|_| ()) })
    }

    fn status(&self) -> BoxFuture<'_, Result<ExternalPenStatus, String>> {
        Box::pin(async move { self.query_status().await })
    }

    fn identify(&self) -> BoxFuture<'_, NodeAnswer> {
        Box::pin(pen_node::probe_node(
            &self.node,
            self.implementation,
            self.timeout,
        ))
    }

    fn yield_rust(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(pen_node::yield_node(&self.node, self.timeout))
    }

    /// Ends the process with the pid the node's status reported, without a down marker. Unix sends SIGTERM, on which
    /// goat2-pen up --foreground ends cleanly. Windows has no such signal for a process without a console, so it is
    /// terminated, as Task Scheduler's /End does to a daemon its task runs; Pen's files are written to survive that. Only a
    /// process that runs this channel's Go program is, checked on the handle that ends it: Windows reuses pids soon.
    fn stop_external(&self, pid: Option<u32>) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let pid = pid
                .filter(|p| *p > 1 && *p != std::process::id())
                .ok_or("the node reported no pid to stop")?;
            #[cfg(unix)]
            {
                let pid =
                    libc::pid_t::try_from(pid).map_err(|_| "the node reported no pid to stop")?;
                // SAFETY: kill only sends SIGTERM to the pid the node itself reported moments ago.
                if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                Ok(())
            }
            #[cfg(windows)]
            {
                use goat2_engine_api::windows_process::{is_alive, terminate_if};
                let channel = self.node.channel;
                if terminate_if(pid, |p| pen_node::is_go_program(channel, &p.image))
                    || !is_alive(pid)
                {
                    return Ok(());
                }
                Err(format!(
                    "process {pid} is not {}.exe, or this user may not end it",
                    pen_node::go_program(channel)
                ))
            }
            #[cfg(not(any(unix, windows)))]
            {
                let _ = pid;
                Err("stopping an external node is not supported here".into())
            }
        })
    }
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
