//! Where the code of an app comes from.

use async_trait::async_trait;
use goat2_contracts::goat_app::GoatAppSource;
use goat2_host_kit::pinned_fetch::pinned_fetch;

use super::refusal;
use crate::api::{ErrorCode, SurfaceError};

/// The largest repository archive that is read. The app in it is held to its own, smaller limit.
const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;

#[async_trait]
pub trait AppSource: Send + Sync {
    /// The zip archive of the repository at the pinned commit.
    async fn archive(&self, source: &GoatAppSource) -> Result<Vec<u8>, Box<SurfaceError>>;
}

/// Public GitHub repositories, read without any account.
pub struct GitHub;

#[async_trait]
impl AppSource for GitHub {
    async fn archive(&self, source: &GoatAppSource) -> Result<Vec<u8>, Box<SurfaceError>> {
        let GoatAppSource {
            owner,
            repo,
            commit_sha,
        } = source;
        let url = format!("https://codeload.github.com/{owner}/{repo}/zip/{commit_sha}");
        let unreachable = |_| {
            let message = "GitHub could not be reached.";
            refusal(ErrorCode::Unavailable, "github_unreachable", message)
        };
        let mut response = (pinned_fetch(&url, &[]).await).map_err(|_| unreachable(()))?;
        if !response.status().is_success() {
            return Err(refusal(
                ErrorCode::NotFound,
                "source_not_found",
                "GitHub has no such commit in a public repository of this name.",
            ));
        }
        let mut archive = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unreachable(()))? {
            if archive.len() + chunk.len() > MAX_ARCHIVE_BYTES {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "source_too_large",
                    "The repository is larger than 64 MiB.",
                ));
            }
            archive.extend_from_slice(&chunk);
        }
        Ok(archive)
    }
}
