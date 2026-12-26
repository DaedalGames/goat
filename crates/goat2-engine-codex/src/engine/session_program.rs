//! Which program a session runs, and whether a process started now would run the same one with
//! the same launch settings ([goat2_engine_api::EngineSession::program_status]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use goat2_engine_api::version_cache::Executable;
use goat2_engine_api::{ProgramStatus, RunningProgram};

use super::*;

/// Per provider instance: how often its launch settings (program, arguments, environment, homes)
/// changed since this host started. One host runs per process.
static LAUNCH_GENERATIONS: LazyLock<Mutex<HashMap<String, Arc<AtomicU64>>>> =
    LazyLock::new(Default::default);

/// The launch settings generation of a provider instance.
pub fn launch_generation(instance_id: &str) -> Arc<AtomicU64> {
    let mut generations = LAUNCH_GENERATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(generations.entry(instance_id.to_owned()).or_default())
}

/// The instance's launch settings changed: its sessions started before this are stale.
pub fn launch_settings_changed(instance_id: &str) {
    launch_generation(instance_id).fetch_add(1, Ordering::AcqRel);
}

/// The file a program is. An npm install starts Codex through a script, which
/// [Executable::read] does not identify, so a script counts by its own file.
#[derive(PartialEq, Eq)]
enum Identity {
    Native(Executable),
    Script {
        path: PathBuf,
        modified: SystemTime,
        size: u64,
        #[cfg(unix)]
        file: (u64, u64),
    },
}

impl Identity {
    fn read(program: &Path) -> Option<Self> {
        let path = program.canonicalize().ok()?;
        if let Some(native) = Executable::read(&path) {
            return Some(Self::Native(native));
        }
        let meta = path.metadata().ok().filter(std::fs::Metadata::is_file)?;
        Some(Self::Script {
            modified: meta.modified().ok()?,
            size: meta.len(),
            #[cfg(unix)]
            file: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino())
            },
            path,
        })
    }
}

/// The program of one start attempt, read before it is spawned: a file replaced while the process
/// starts then counts as replaced.
pub(super) struct SpawnedProgram {
    path: PathBuf,
    identity: Option<Identity>,
    /// How a new start finds its program. None when this one is a later PATH candidate, taken
    /// because an earlier one is broken: a new start tries that one first again, which says
    /// nothing about this program, so only this file is watched.
    lookup: Option<Lookup>,
}

struct Lookup {
    program: PathBuf,
    path: Option<OsString>,
    cwd: Option<PathBuf>,
}

impl Lookup {
    fn resolve(&self) -> std::io::Result<PathBuf> {
        crate::process::resolve_program(&self.program, self.path.as_deref(), self.cwd.as_deref())
    }
}

impl SpawnedProgram {
    pub(super) fn read(launch: &Launch, candidate: &Launch) -> Self {
        let path = candidate
            .resolved_program()
            .unwrap_or_else(|_| candidate.program.clone());
        let lookup = Lookup {
            program: launch.program.clone(),
            path: launch.child_path(),
            cwd: launch.cwd.clone(),
        };
        let first = lookup.resolve().is_ok_and(|first| first == path);
        Self {
            identity: Identity::read(&path),
            lookup: first.then_some(lookup),
            path,
        }
    }
}

/// What a session knows about its own program.
pub(super) struct SessionProgram {
    running: RunningProgram,
    spawned: SpawnedProgram,
    launch_generation: Arc<AtomicU64>,
    spawned_generation: u64,
}

impl SessionProgram {
    /// `generation`: the instance's counter and its value when the start began.
    pub(super) fn new(
        spawned: SpawnedProgram,
        version: Option<String>,
        redact: &Redactor,
        (launch_generation, spawned_generation): (Arc<AtomicU64>, u64),
    ) -> Self {
        Self {
            running: RunningProgram {
                path: redact.apply(&spawned.path.display().to_string()),
                version,
            },
            spawned,
            launch_generation,
            spawned_generation,
        }
    }

    pub(super) fn running(&self) -> RunningProgram {
        self.running.clone()
    }

    pub(super) fn status(&self) -> ProgramStatus {
        if self.launch_generation.load(Ordering::Acquire) != self.spawned_generation {
            return ProgramStatus::Stale;
        }
        let now = match &self.spawned.lookup {
            Some(lookup) => lookup.resolve().ok(),
            None => Some(self.spawned.path.clone()),
        };
        match (
            &self.spawned.identity,
            now.as_deref().and_then(Identity::read),
        ) {
            (Some(spawned), Some(now)) if *spawned == now => ProgramStatus::Current,
            (Some(_), Some(_)) => ProgramStatus::Stale,
            _ => ProgramStatus::Unknown,
        }
    }
}
