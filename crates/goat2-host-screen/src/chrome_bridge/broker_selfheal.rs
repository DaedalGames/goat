//! Keeps the token file of a running host in place. Every new browser connection reads it, so without the file no
//! browser could connect until the next host start. A lost socket is not repaired here.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::chrome_bridge::auth::{
    AuthError, BridgeSecret, bridge_token_path, read_bridge_secret, write_bridge_secret,
};

/// As long as the longest pause between two connection attempts of the shim.
const CHECK_EVERY: Duration = Duration::from_secs(15);

/// Dropping it ends the task without touching the file.
pub(super) struct TokenKeeper {
    data_dir: PathBuf,
    secret: BridgeSecret,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl TokenKeeper {
    pub(super) fn start(data_dir: &Path, secret: BridgeSecret) -> Self {
        let (stop, mut stopped) = oneshot::channel();
        let (dir, token) = (data_dir.to_owned(), secret.clone());
        let task = tokio::spawn(async move {
            let mut failing = false;
            loop {
                tokio::select! {
                    biased;
                    _ = &mut stopped => return,
                    () = tokio::time::sleep(CHECK_EVERY) => {}
                }
                let (dir, token) = (dir.clone(), token.clone());
                let checked = tokio::task::spawn_blocking(move || repair(&dir, &token)).await;
                match checked {
                    Ok(Ok(repaired)) => {
                        failing = false;
                        if repaired {
                            tracing::warn!("chrome bridge token file was lost and is back");
                        }
                    }
                    Ok(Err(error)) if !failing => {
                        failing = true;
                        tracing::warn!(%error, "chrome bridge token file could not be restored");
                    }
                    Ok(Err(_)) => {}
                    Err(_) => return,
                }
            }
        });
        Self {
            data_dir: data_dir.to_owned(),
            secret,
            stop,
            task,
        }
    }

    /// Ends the task, a write in progress included, and only then removes the token of this host.
    pub(super) async fn stop_and_remove(self) {
        drop(self.stop);
        let _ = self.task.await;
        if !read_bridge_secret(&self.data_dir).is_ok_and(|found| found != self.secret) {
            let _ = std::fs::remove_file(bridge_token_path(&self.data_dir));
        }
    }
}

/// Restores a token that is missing, a symlink or unreadable. A valid token of another host stays.
pub(in crate::chrome_bridge) fn repair(
    data_dir: &Path,
    secret: &BridgeSecret,
) -> Result<bool, AuthError> {
    if read_bridge_secret(data_dir).is_ok() {
        return Ok(false);
    }
    write_bridge_secret(data_dir, secret)?;
    Ok(true)
}
