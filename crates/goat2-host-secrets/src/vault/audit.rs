//! The Vault's history on disk: one line for each use or change of an entry, never a value.
//!
//! Each line holds the hash of the line before it, so a line that was changed or taken out in between shows. That does not
//! stop somebody who can write the file: they can cut its end or make the whole chain again.

use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use goat2_contracts::{ThreadId, VaultAuditAction, VaultAuditEntry};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{ManagedSecretsVault, VaultError, blocking};

pub(super) const AUDIT_FILE: &str = "vault-audit.jsonl";
/// The file before this one. The chain goes on from it.
const EARLIER_FILE: &str = "vault-audit.1.jsonl";
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Far more than one line, which holds two ids and a site.
const TAIL_BYTES: u64 = 64 * 1024;

#[derive(Serialize, Deserialize)]
struct Line {
    seq: u64,
    /// The hash of the line before. Empty in the first one.
    prev: String,
    hash: String,
    entry: VaultAuditEntry,
}

impl Line {
    fn after(last: Option<&Self>, entry: VaultAuditEntry) -> Result<Self, VaultError> {
        let (seq, prev) = last.map_or((1, String::new()), |last| (last.seq + 1, last.hash.clone()));
        let hash = Self::digest(seq, &prev, &entry)?;
        Ok(Self {
            seq,
            prev,
            hash,
            entry,
        })
    }

    fn digest(seq: u64, prev: &str, entry: &VaultAuditEntry) -> Result<String, VaultError> {
        let text = serde_json::to_vec(&(seq, prev, entry)).map_err(|_| VaultError::Storage)?;
        Ok(Sha256::digest(text)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    }

    fn read(text: &[u8]) -> Option<Self> {
        let line: Self = serde_json::from_slice(text).ok()?;
        let hash = Self::digest(line.seq, &line.prev, &line.entry).ok()?;
        (hash == line.hash).then_some(line)
    }
}

/// Adds a line and syncs it. The caller holds the Vault, so no other process writes at the same time. A line that a crash
/// cut off stays, on a line of its own, and the chain goes on from the last whole one.
fn append(dir: &Path, entry: VaultAuditEntry) -> std::io::Result<()> {
    let path = dir.join(AUDIT_FILE);
    let mut tail = Vec::new();
    let mut full = false;
    match std::fs::symlink_metadata(&path) {
        Ok(found) if found.is_file() => {
            let mut file = std::fs::File::open(&path)?;
            file.seek(SeekFrom::Start(found.len().saturating_sub(TAIL_BYTES)))?;
            file.take(TAIL_BYTES).read_to_end(&mut tail)?;
            full = found.len() >= MAX_FILE_BYTES;
        }
        Ok(_) => return Err(std::io::Error::other("the history is not a file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let last = tail.rsplit(|byte| *byte == b'\n').find_map(Line::read);
    if last.is_none() && !tail.is_empty() {
        tracing::warn!("the Vault's history is damaged, so its chain starts again");
    }
    let line = Line::after(last.as_ref(), entry).map_err(std::io::Error::other)?;
    let mut text = Vec::new();
    if full {
        std::fs::rename(&path, dir.join(EARLIER_FILE))?;
    } else if tail.last().is_some_and(|byte| *byte != b'\n') {
        text.push(b'\n');
    }
    serde_json::to_writer(&mut text, &line)?;
    text.push(b'\n');
    let mut file = goat2_engine_api::private_fs::open_private_append(&path)?;
    file.write_all(&text)?;
    file.sync_all()
}

impl ManagedSecretsVault {
    /// Call when nothing else can refuse the use, right before the value of entry `id` leaves the Vault for a page or a
    /// site. After an error it must not leave.
    pub(crate) fn record_use(
        &self,
        id: &str,
        thread: Option<&ThreadId>,
        origin: &str,
    ) -> Result<(), VaultError> {
        let at = goat2_engine_api::rfc3339_ms((self.clock)());
        let entry = VaultAuditEntry {
            at: at.clone(),
            action: VaultAuditAction::Filled,
            item_id: Some(id.to_owned()),
            thread_id: thread.cloned(),
            origin: Some(origin.to_owned()),
        };
        let _dir_guard = self.dir_lock.lock().unwrap_or_else(|p| p.into_inner());
        blocking(|| {
            let _held = self.core.hold()?;
            append(&self.dir, entry).map_err(|error| {
                tracing::warn!(kind = ?error.kind(), "a use of the Vault could not be written down");
                VaultError::Storage
            })?;
            // Only for display, so a list that cannot be written holds up nothing.
            let mut index = self.read_index()?;
            if let Some(entry) = index.entries.iter_mut().find(|entry| entry.id == id) {
                entry.last_used_at = Some(at);
                let _ = self.write_index(&index);
            }
            Ok(())
        })
    }

    /// For a change that is done already. No value leaves, so a failure is only logged. The caller holds the Vault.
    pub(super) fn record_change(&self, action: VaultAuditAction, id: &str) {
        let entry = VaultAuditEntry {
            at: goat2_engine_api::rfc3339_ms((self.clock)()),
            action,
            item_id: Some(id.to_owned()),
            thread_id: None,
            origin: None,
        };
        if let Err(error) = append(&self.dir, entry) {
            tracing::warn!(kind = ?error.kind(), "a change of the Vault could not be written down");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> VaultAuditEntry {
        VaultAuditEntry {
            at: "2026-12-31T00:00:00.000Z".into(),
            action: VaultAuditAction::Filled,
            item_id: Some(id.into()),
            thread_id: None,
            origin: None,
        }
    }

    /// The whole lines, and whether each one follows the one before.
    fn chain(path: &Path) -> (Vec<String>, bool) {
        let text = std::fs::read(path).unwrap();
        let lines: Vec<_> = text.split(|b| *b == b'\n').filter_map(Line::read).collect();
        let mut last: Option<&Line> = None;
        let follows = lines.iter().all(|line| {
            let prev = last.replace(line);
            line.seq == prev.map_or(1, |p| p.seq + 1) && line.prev == prev.map_or("", |p| &p.hash)
        });
        let ids = lines.iter().map(|line| line.entry.item_id.clone().unwrap());
        (ids.collect(), follows)
    }

    #[test]
    fn a_changed_or_missing_line_breaks_the_chain_and_a_cut_off_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AUDIT_FILE);
        for id in ["a", "b"] {
            append(dir.path(), entry(id)).unwrap();
        }
        // A crash in the middle of a line.
        let whole = std::fs::read(&path).unwrap();
        let mut cut = whole.clone();
        cut.extend_from_slice(&whole[..40]);
        std::fs::write(&path, &cut).unwrap();
        append(dir.path(), entry("c")).unwrap();
        assert_eq!(
            chain(&path),
            (["a", "b", "c"].map(String::from).to_vec(), true)
        );
        assert!(goat2_engine_api::private_fs::is_private(&path).unwrap());

        let text = std::fs::read_to_string(&path).unwrap();
        let without = |id: &str| {
            let keep = |line: &&str| !line.contains(&format!("\"itemId\":\"{id}\""));
            text.lines().filter(keep).collect::<Vec<_>>().join("\n") + "\n"
        };
        for changed in [
            without("b"),
            text.replace("\"itemId\":\"b\"", "\"itemId\":\"x\""),
        ] {
            std::fs::write(&path, changed).unwrap();
            assert!(!chain(&path).1);
        }
        // A full file moves aside, and the chain goes on in the next one.
        std::fs::write(&path, &whole).unwrap();
        let grown = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        grown.set_len(MAX_FILE_BYTES - whole.len() as u64).unwrap();
        (&grown)
            .write_all(&[b"\n", &whole[..], &whole[..]].concat())
            .unwrap();
        append(dir.path(), entry("e")).unwrap();
        let next = Line::read(std::fs::read(&path).unwrap().trim_ascii_end()).unwrap();
        let before = Line::read(
            whole
                .trim_ascii_end()
                .rsplit(|b| *b == b'\n')
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!((next.seq, &next.prev), (before.seq + 1, &before.hash));
        assert!(dir.path().join(EARLIER_FILE).exists());
        // Nothing left to go on from: uses are still written down.
        std::fs::write(&path, "damaged\n").unwrap();
        append(dir.path(), entry("d")).unwrap();
        assert_eq!(chain(&path), (vec!["d".into()], true));
    }

    #[cfg(unix)]
    #[test]
    fn a_history_that_is_a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::write(&elsewhere, "").unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(AUDIT_FILE)).unwrap();
        append(dir.path(), entry("a")).unwrap_err();
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"");
    }
}
