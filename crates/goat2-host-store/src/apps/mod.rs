//! Installed GOAT apps under `<dataDir>/apps/`: the registry (`apps.sqlite`), their files and their
//! storage. The files of the pinned commit are the `base` layer. A person's own changes are the
//! `overlay` layer over it, so an update moves the base and keeps them, and neither layer ever holds what
//! the app stored: that is in `kv/`.

mod files;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use goat2_contracts::ArtifactId;
use goat2_contracts::goat_app::{
    GOAT_APP_MANIFEST_FILE, GOAT_APP_MAX_BUNDLE_BYTES, GOAT_APP_MAX_FILES, GoatAppInfo,
    GoatAppManifest, GoatAppPermissions, GoatAppRemix, GoatAppSource, goat_app_mime,
    goat_app_path_ok,
};
use goat2_host_kit::primitives::sha256_hex;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::artifacts::{Clock, blobs, kv, sqlite};
pub use files::AppFile;
use files::Files;

const SCHEMA_VERSION: u32 = 1;
/// A canvas saves while a person draws, which an artifact's 30 writes a minute do not allow.
const KV_WRITES_PER_MINUTE: u32 = 240;

const SCHEMA: &str = "
CREATE TABLE apps (
  app_id TEXT PRIMARY KEY NOT NULL,
  slug TEXT NOT NULL UNIQUE,
  manifest TEXT NOT NULL,
  source TEXT NOT NULL,
  permissions TEXT NOT NULL,
  sidecar_consent TEXT,
  installed_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE app_files (
  app_id TEXT NOT NULL REFERENCES apps(app_id) ON DELETE CASCADE,
  layer TEXT NOT NULL CHECK (layer IN ('base', 'overlay')),
  path TEXT NOT NULL,
  sha256 TEXT,
  size INTEGER NOT NULL,
  PRIMARY KEY (app_id, layer, path)
) STRICT;
CREATE INDEX idx_app_files_sha ON app_files(sha256);
PRAGMA user_version = 1;
";

#[derive(Debug, thiserror::Error)]
pub enum AppStoreError {
    #[error("the app is not installed")]
    NotFound,
    /// The id or the slug belongs to an installed app.
    #[error("{app_id} from {repo} is already installed under this id or slug")]
    AlreadyInstalled { app_id: String, repo: String },
    #[error("{0}")]
    Invalid(String),
    #[error("the app store holds damaged data")]
    Corrupt,
    #[error("the app store could not read or write its files")]
    Io(#[from] std::io::Error),
    #[error("the app database failed")]
    Database,
}

impl From<rusqlite::Error> for AppStoreError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Database
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T, AppStoreError> {
    Err(AppStoreError::Invalid(message.into()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// One installed app.
#[derive(Debug, Clone, PartialEq)]
pub struct AppRecord {
    pub manifest: GoatAppManifest,
    /// The manifest as its author wrote it.
    pub manifest_text: String,
    pub source: GoatAppSource,
    pub permissions: GoatAppPermissions,
    /// The files that run, by path, the person's own changes included.
    pub files: BTreeMap<String, StoredFile>,
    /// The paths the person changed or removed.
    pub modified: Vec<String>,
    /// SHA-256 over the manifest and [Self::files].
    pub bundle_id: String,
    /// The bundle whose program a person allowed.
    consented_bundle: Option<String>,
    pub installed_at_ms: u64,
    pub updated_at_ms: u64,
}

impl AppRecord {
    pub fn app_id(&self) -> &str {
        &self.manifest.id
    }

    /// Consent is for one exact bundle: other code, or another command, needs a new one.
    pub fn sidecar_consented(&self) -> bool {
        self.consented_bundle.as_deref() == Some(self.bundle_id.as_str())
    }

    pub fn bundle_bytes(&self) -> u64 {
        self.files.values().map(|file| file.size).sum()
    }

    /// The key of this app's storage. No artifact has it: artifact ids are random, and apps keep
    /// their storage in a folder of their own.
    pub fn storage_id(&self) -> ArtifactId {
        let digest = sha256_hex(format!("goat-app:{}", self.app_id()).as_bytes());
        ArtifactId::new(format!("{}{}", ArtifactId::PREFIX, &digest[..32]))
    }

    fn not_granted(&self) -> Vec<&'static str> {
        let (asked, granted) = (&self.manifest.permissions, &self.permissions);
        let sidecar = self.manifest.runtime.sidecar.is_some();
        [
            ("storage", asked.storage, granted.storage),
            ("composerChip", asked.composer_chip, granted.composer_chip),
            ("localAgent", asked.local_agent, granted.local_agent),
            ("sidecar", sidecar, self.sidecar_consented()),
        ]
        .into_iter()
        .filter(|(_, asked, granted)| *asked && !granted)
        .map(|(name, ..)| name)
        .collect()
    }

    pub fn info(&self) -> GoatAppInfo {
        let changed = self.modified.len();
        GoatAppInfo {
            manifest: self.manifest.clone(),
            source: self.source.info(),
            permissions: self.permissions,
            sidecar_consent_accepted: self.sidecar_consented(),
            not_granted: self.not_granted(),
            remix: (changed > 0).then(|| GoatAppRemix {
                active: true,
                modified_files: self.modified.clone(),
                diff_summary: format!("{changed} changed on this machine"),
            }),
            bundle_id: self.bundle_id.clone(),
            bundle_bytes: self.bundle_bytes(),
            installed_at_ms: self.installed_at_ms,
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// What a person changes in their copy of an app. `None` takes the file away.
pub type Remix = BTreeMap<String, Option<Vec<u8>>>;

pub struct AppStore {
    db: Mutex<Connection>,
    files: Files,
    kv: kv::ArtifactKv,
    clock: Clock,
}

impl AppStore {
    pub fn open(data_dir: &Path, clock: Clock) -> Result<Self, AppStoreError> {
        let root = std::fs::canonicalize(data_dir)?.join("apps");
        blobs::ensure_dir_durable(&root)?;
        let path = root.join("apps.sqlite");
        let database = |_| AppStoreError::Database;
        let mut conn = sqlite::open_raw(&path, true).map_err(database)?;
        let version = sqlite::user_version(&conn).map_err(database)?;
        if version > SCHEMA_VERSION {
            return invalid("the app database was written by a newer GOAT");
        }
        sqlite::configure(&conn).map_err(database)?;
        if version == 0 {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA)?;
            tx.commit()?;
        }
        sqlite::harden_files(&path).map_err(database)?;
        let limits = kv::KvLimits {
            max_writes_per_minute: KV_WRITES_PER_MINUTE,
            ..kv::KvLimits::default()
        };
        let files = Files::open(&root)?;
        files.sweep(&named_files(&conn)?)?;
        Ok(Self {
            db: Mutex::new(conn),
            files,
            kv: kv::ArtifactKv::new(root.join(kv::KV_DIR), limits, clock.clone()),
            clock,
        })
    }

    /// The storage of every app, by [AppRecord::storage_id].
    pub fn kv(&self) -> &kv::ArtifactKv {
        &self.kv
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn list(&self) -> Result<Vec<AppRecord>, AppStoreError> {
        let db = self.db();
        let mut ids = db.prepare_cached("SELECT app_id FROM apps ORDER BY app_id")?;
        let ids: Vec<String> = ids
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        ids.iter().map(|id| load(&db, id)).collect()
    }

    pub fn get(&self, app_id: &str) -> Result<AppRecord, AppStoreError> {
        load(&self.db(), app_id)
    }

    /// Adds an app nobody has installed yet. It never takes the place of another one.
    pub fn install(
        &self,
        manifest_text: &str,
        source: &GoatAppSource,
        files: &[AppFile],
    ) -> Result<AppRecord, AppStoreError> {
        let manifest = &check_bundle(manifest_text, files)?;
        self.write(|tx| {
            let taken: Option<String> = tx
                .query_row(
                    "SELECT app_id FROM apps WHERE app_id = ?1 OR slug = ?2",
                    [&manifest.id, &manifest.slug],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(app_id) = taken {
                let repo = load(tx, &app_id)?.source.canonical_repo();
                return Err(AppStoreError::AlreadyInstalled { app_id, repo });
            }
            let now = self.now();
            tx.execute(
                "INSERT INTO apps VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?6)",
                params![
                    manifest.id,
                    manifest.slug,
                    manifest_text,
                    json(source)?,
                    json(&manifest.permissions.granted_at_install())?,
                    now
                ],
            )?;
            self.put_base(tx, &manifest.id, files)?;
            load(tx, &manifest.id)
        })
    }

    /// Moves the pin to another commit of the same repository. The person's changes stay, and so do
    /// their grants, but for what the new version adds ([GoatAppPermissions::after_update]).
    pub fn update(
        &self,
        manifest_text: &str,
        source: &GoatAppSource,
        files: &[AppFile],
    ) -> Result<AppRecord, AppStoreError> {
        let manifest = &check_bundle(manifest_text, files)?;
        self.write(|tx| {
            let old = load(tx, &manifest.id)?;
            if old.manifest.slug != manifest.slug
                || old.source.canonical_repo() != source.canonical_repo()
            {
                return invalid("an update must keep the app's id, slug and repository");
            }
            let permissions = old.permissions.after_update(&old.manifest, manifest);
            tx.execute(
                "UPDATE apps SET manifest = ?2, source = ?3, permissions = ?4, updated_at_ms = ?5 WHERE app_id = ?1",
                params![manifest.id, manifest_text, json(source)?, json(&permissions)?, self.now()],
            )?;
            tx.execute(
                "DELETE FROM app_files WHERE app_id = ?1 AND layer = 'base'",
                [&manifest.id],
            )?;
            self.put_base(tx, &manifest.id, files)?;
            checked(load(tx, &manifest.id)?)
        })
    }

    /// Changes grants. `consent` allows or forbids the program of the bundle installed right now.
    pub fn set_permissions(
        &self,
        app_id: &str,
        change: impl FnOnce(&AppRecord) -> Result<GoatAppPermissions, AppStoreError>,
        consent: Option<bool>,
    ) -> Result<AppRecord, AppStoreError> {
        self.write(|tx| {
            let app = load(tx, app_id)?;
            let consented = match consent {
                Some(true) => Some(app.bundle_id.clone()),
                Some(false) => None,
                None => app.consented_bundle.clone(),
            };
            tx.execute(
                "UPDATE apps SET permissions = ?2, sidecar_consent = ?3, updated_at_ms = ?4 WHERE app_id = ?1",
                params![app_id, json(&change(&app)?)?, consented, self.now()],
            )?;
            load(tx, app_id)
        })
    }

    /// Lays `remix` over the person's earlier changes; `None` drops all of them. The pin stays.
    pub fn remix(&self, app_id: &str, remix: Option<&Remix>) -> Result<AppRecord, AppStoreError> {
        self.write(|tx| {
            load(tx, app_id)?;
            if remix.is_none() {
                tx.execute(
                    "DELETE FROM app_files WHERE app_id = ?1 AND layer = 'overlay'",
                    [app_id],
                )?;
            }
            for (path, bytes) in remix.into_iter().flatten() {
                check_path(path)?;
                let stored = match bytes {
                    Some(bytes) => Some(self.files.put(&AppFile {
                        path: path.clone(),
                        bytes: bytes.clone(),
                    })?),
                    None => None,
                };
                tx.execute(
                    "INSERT OR REPLACE INTO app_files VALUES (?1, 'overlay', ?2, ?3, ?4)",
                    params![
                        app_id,
                        path,
                        stored.as_ref().map(|file| &file.sha256),
                        stored.as_ref().map_or(0, |file| file.size as i64)
                    ],
                )?;
            }
            tx.execute(
                "UPDATE apps SET updated_at_ms = ?2 WHERE app_id = ?1",
                params![app_id, self.now()],
            )?;
            checked(load(tx, app_id)?)
        })
    }

    /// Takes the app away, with what it stored.
    pub fn uninstall(&self, app_id: &str) -> Result<AppRecord, AppStoreError> {
        let app = self.write(|tx| {
            let app = load(tx, app_id)?;
            tx.execute("DELETE FROM apps WHERE app_id = ?1", [app_id])?;
            Ok(app)
        })?;
        self.kv
            .remove_artifact(&app.storage_id())
            .map_err(|_| AppStoreError::Database)?;
        self.files.remove_unpacked(app_id)?;
        Ok(app)
    }

    /// Writes the files of `app` into a fresh folder for its program. The one before it must have ended.
    pub fn unpack(&self, app: &AppRecord) -> Result<PathBuf, AppStoreError> {
        (self.files).unpack(app.app_id(), &app.bundle_id, app.files.values())
    }

    pub fn read_file(&self, file: &StoredFile) -> Result<Vec<u8>, AppStoreError> {
        self.files.read(file)
    }

    fn now(&self) -> i64 {
        i64::try_from((self.clock)()).unwrap_or(i64::MAX)
    }

    fn put_base(
        &self,
        tx: &Transaction<'_>,
        app_id: &str,
        files: &[AppFile],
    ) -> Result<(), AppStoreError> {
        for file in files {
            let stored = self.files.put(file)?;
            tx.execute(
                "INSERT INTO app_files VALUES (?1, 'base', ?2, ?3, ?4)",
                params![app_id, stored.path, stored.sha256, stored.size as i64],
            )?;
        }
        Ok(())
    }

    /// One change of the registry, then the files that nothing names any more are removed. The lock
    /// covers both, so a file is never removed while another change starts to use it.
    fn write<T>(
        &self,
        change: impl FnOnce(&Transaction<'_>) -> Result<T, AppStoreError>,
    ) -> Result<T, AppStoreError> {
        let mut db = self.db();
        let before = named_files(&db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = change(&tx)?;
        tx.commit()?;
        let after = named_files(&db)?;
        for sha256 in before.iter().filter(|sha256| !after.contains(*sha256)) {
            if let Err(error) = self.files.remove(sha256) {
                tracing::warn!(kind = %error.kind(), "an unused app file could not be removed");
            }
        }
        Ok(changed)
    }
}

fn named_files(conn: &Connection) -> Result<BTreeSet<String>, AppStoreError> {
    let mut named =
        conn.prepare_cached("SELECT DISTINCT sha256 FROM app_files WHERE sha256 IS NOT NULL")?;
    Ok(named
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

fn json(value: &impl Serialize) -> Result<String, AppStoreError> {
    serde_json::to_string(value).map_err(|_| AppStoreError::Corrupt)
}

fn parsed<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, AppStoreError> {
    serde_json::from_str(text).map_err(|_| AppStoreError::Corrupt)
}

fn check_path(path: &str) -> Result<(), AppStoreError> {
    if path == GOAT_APP_MANIFEST_FILE || !goat_app_path_ok(path) || goat_app_mime(path).is_none() {
        return invalid(
            "an app holds .html, .js, .css, .wasm, .svg and .png files at relative paths",
        );
    }
    Ok(())
}

fn check_bundle(manifest_text: &str, files: &[AppFile]) -> Result<GoatAppManifest, AppStoreError> {
    let manifest = GoatAppManifest::parse(manifest_text.as_bytes()).or_else(|e| invalid(e.0))?;
    files.iter().try_for_each(|file| check_path(&file.path))?;
    let sizes = files.iter().map(|file| file.bytes.len() as u64);
    check_size(&manifest, files.len(), sizes.sum())?;
    Ok(manifest)
}

fn check_size(manifest: &GoatAppManifest, count: usize, bytes: u64) -> Result<(), AppStoreError> {
    let most = manifest
        .runtime
        .bundle_max_bytes
        .min(GOAT_APP_MAX_BUNDLE_BYTES);
    if count > GOAT_APP_MAX_FILES || bytes > most {
        return invalid(format!(
            "an app has at most {GOAT_APP_MAX_FILES} files and {most} bytes"
        ));
    }
    Ok(())
}

/// The rules of a bundle, for the files that run after an update or a remix.
fn checked(app: AppRecord) -> Result<AppRecord, AppStoreError> {
    check_size(&app.manifest, app.files.len(), app.bundle_bytes())?;
    if let Some(entry) = &app.manifest.runtime.entry
        && !app.files.contains_key(entry)
    {
        return invalid("the app's page is missing");
    }
    Ok(app)
}

fn load(conn: &Connection, app_id: &str) -> Result<AppRecord, AppStoreError> {
    let row = conn
        .prepare_cached("SELECT manifest, source, permissions, sidecar_consent, installed_at_ms, updated_at_ms FROM apps WHERE app_id = ?1")?
        .query_row([app_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .optional()?
        .ok_or(AppStoreError::NotFound)?;
    let mut files = BTreeMap::new();
    let mut modified = Vec::new();
    // `base` sorts before `overlay`, so the person's own files win.
    let mut layers = conn.prepare_cached(
        "SELECT layer, path, sha256, size FROM app_files WHERE app_id = ?1 ORDER BY layer, path",
    )?;
    let mut rows = layers.query([app_id])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(1)?;
        if row.get_ref(0)?.as_str().ok() == Some("overlay") {
            modified.push(path.clone());
        }
        match row.get::<_, Option<String>>(2)? {
            Some(sha256) => {
                let size = row.get::<_, i64>(3)?.unsigned_abs();
                files.insert(path.clone(), StoredFile { path, sha256, size });
            }
            None => {
                files.remove(&path);
            }
        }
    }
    let (manifest, source, permissions, consented_bundle, installed, updated) = row;
    let stored: Vec<_> = files.values().collect();
    let bundle_id = sha256_hex(format!("{manifest}\n{}", json(&stored)?).as_bytes());
    Ok(AppRecord {
        manifest: parsed(&manifest)?,
        manifest_text: manifest,
        source: parsed(&source)?,
        permissions: parsed(&permissions)?,
        files,
        modified,
        bundle_id,
        consented_bundle,
        installed_at_ms: installed.unsigned_abs(),
        updated_at_ms: updated.unsigned_abs(),
    })
}

#[cfg(test)]
mod tests;
