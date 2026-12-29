//! Fast read-only git probes used by checkpoint capture to combine and parallelize metadata lookups.

use std::path::{Path, PathBuf};

use super::git::{Git, GitError, Overflow};

/// The HEAD commit and its tree OID in one git call; `None` on an unborn branch.
pub(super) async fn resolve_head_and_tree(
    cwd: &Path,
) -> Result<Option<(String, String)>, GitError> {
    let out = Git::new(
        cwd,
        ["rev-parse", "--quiet", "HEAD^{commit}", "HEAD^{tree}", "--"],
    )
    .allow_nonzero()
    .run()
    .await?;
    if out.code != 0 {
        return Ok(None);
    }
    let text = out.text();
    let mut lines = text.lines();
    let (Some(commit), Some(tree)) = (lines.next(), lines.next()) else {
        return Ok(None);
    };
    Ok((!commit.is_empty() && !tree.is_empty()).then(|| (commit.to_owned(), tree.to_owned())))
}

/// Resolve both `--git-common-dir` and `--git-path index` in one git call.
pub(super) async fn git_common_and_index(cwd: &Path) -> Result<(PathBuf, PathBuf), GitError> {
    let out = Git::new(
        cwd,
        [
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--git-path",
            "index",
        ],
    )
    .run()
    .await?;
    let text = out.text();
    let mut lines = text.lines();
    let common = lines.next().unwrap_or_default();
    let index = lines.next().unwrap_or_default();
    Ok((PathBuf::from(common), PathBuf::from(index)))
}

/// True when `cwd` has no tracked, staged, or untracked non-ignored changes relative to HEAD
/// and no assume-unchanged / skip-worktree index entries under `cwd`.
pub(super) async fn is_clean_worktree_under(cwd: &Path, index_cfg: &[String]) -> bool {
    let mut status_args: Vec<String> = index_cfg.to_vec();
    status_args.extend([
        "status".into(),
        "--porcelain=v1".into(),
        "-z".into(),
        "--untracked-files=normal".into(),
        "--ignore-submodules=none".into(),
        "--".into(),
        ".".into(),
    ]);
    let status_fut = Git::new(cwd, status_args)
        .allow_nonzero()
        .max_output(4_096, Overflow::Truncate)
        .run();
    let mut ls_args: Vec<String> = index_cfg.to_vec();
    ls_args.extend([
        "ls-files".into(),
        "--full-name".into(),
        "--stage".into(),
        "-v".into(),
        "-z".into(),
        "--".into(),
        ".".into(),
    ]);
    let flags_fut = async {
        let mut flagged = false;
        let mut record_start = true;
        let mut on_chunk = |chunk: &[u8]| -> bool {
            for &b in chunk {
                if record_start && (b.is_ascii_lowercase() || b == b'S') {
                    flagged = true;
                    return false;
                }
                record_start = b == 0;
            }
            true
        };
        let res = Git::new(cwd, ls_args).scan(&mut on_chunk).await;
        res.is_ok() && !flagged
    };
    let (status, no_flags) = tokio::join!(status_fut, flags_fut);
    matches!(status, Ok(out) if out.code == 0 && !out.truncated && out.stdout.is_empty())
        && no_flags
}
