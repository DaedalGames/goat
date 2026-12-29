//! Declarative team routine parsing, directory loading, UI listing, and prompt reference
//! resolution (split from team_routines.rs).

use std::collections::HashSet;
use std::path::Path;

use goat2_host_ports::scheduled_tasks::ScheduleError;

use super::{
    StepFailurePolicy, TEAM_ROUTINE_INLINE_PREFIX, TEAM_ROUTINE_REF_PREFIX, TeamRoutineSpec,
    is_safe_id,
};

/// Maximum size in bytes accepted for a declarative team routine file or inline JSON payload.
const MAX_TEAM_ROUTINE_FILE_BYTES: usize = 128 * 1024;
/// Maximum number of `.toml`/`.json` files inspected in `<dataDir>/team-routines/`.
const MAX_TEAM_ROUTINE_FILES: usize = 128;
/// Maximum length of a sanitized UI parse issue message.
const MAX_ISSUE_MESSAGE_CHARS: usize = 160;

/// Parses a declarative [`TeamRoutineSpec`] from JSON or TOML and validates its DAG.
pub fn parse_team_routine_str(raw: &str) -> Result<TeamRoutineSpec, ScheduleError> {
    if raw.len() > MAX_TEAM_ROUTINE_FILE_BYTES {
        return Err(ScheduleError::InvalidRequest(
            "team routine definition exceeds maximum allowed size".to_owned(),
        ));
    }
    let trimmed = raw.trim();
    let spec: TeamRoutineSpec = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed)
            .map_err(|_| ScheduleError::InvalidRequest("invalid team routine JSON".to_owned()))?
    } else {
        toml::from_str(trimmed)
            .map_err(|_| ScheduleError::InvalidRequest("invalid team routine TOML".to_owned()))?
    };
    spec.validate()?;
    Ok(spec)
}

fn sanitize_issue_message(raw: &str) -> String {
    let redacted = goat2_secret_redaction::redact_text(raw);
    let cleaned: String = redacted
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for ch in normalized.chars().take(MAX_ISSUE_MESSAGE_CHARS) {
        out.push(ch);
    }
    if out.is_empty() {
        "invalid team routine definition".to_owned()
    } else {
        out
    }
}

fn sanitize_read_error(err: &std::io::Error) -> &'static str {
    match err.kind() {
        std::io::ErrorKind::InvalidInput => {
            "file must be a regular file (symlinks are not allowed)"
        }
        std::io::ErrorKind::InvalidData => {
            if err.to_string().contains("UTF-8") {
                "file is not valid UTF-8"
            } else {
                "file exceeds maximum allowed size"
            }
        }
        std::io::ErrorKind::PermissionDenied => "file is not readable",
        _ => "file could not be read",
    }
}

fn team_routine_stem_and_rank(file_name: &str) -> Option<(&str, u8)> {
    if let Some(stem) = file_name.strip_suffix(".toml") {
        Some((stem, 0))
    } else if let Some(stem) = file_name.strip_suffix(".json") {
        Some((stem, 1))
    } else {
        None
    }
}

/// Loads all valid `.toml` and `.json` team routine specs from `<dataDir>/team-routines/`.
pub fn load_team_routines_dir(dir: &Path) -> Result<Vec<TeamRoutineSpec>, ScheduleError> {
    if !goat2_host_kit::durable_fs::ensure_regular_dir_nofollow(dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidInput {
            ScheduleError::PermissionDenied(
                "team-routines directory must be a regular directory".to_owned(),
            )
        } else {
            ScheduleError::Internal(format!("inspect team-routines dir: {e}"))
        }
    })? {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(dir)
        .map_err(|e| ScheduleError::Internal(format!("read team-routines dir: {e}")))?;
    let mut specs = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if team_routine_stem_and_rank(&file_name).is_none() {
            continue;
        }
        let raw = goat2_host_kit::durable_fs::read_confined_utf8_file(
            dir,
            &file_name,
            MAX_TEAM_ROUTINE_FILE_BYTES,
        )
        .map_err(|e| ScheduleError::InvalidRequest(sanitize_read_error(&e).to_owned()))?;
        specs.push(parse_team_routine_str(&raw)?);
    }
    specs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(specs)
}

/// Loads valid `.toml` and `.json` team routine specs from `<dataDir>/team-routines/`, collecting
/// non-fatal, sanitized parse/validation issues per file so one malformed file does not hide
/// healthy routines.
pub fn list_team_routines_for_ui(
    dir: &Path,
) -> Result<goat2_contracts::TeamRoutinesListResult, ScheduleError> {
    if !goat2_host_kit::durable_fs::ensure_regular_dir_nofollow(dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidInput {
            ScheduleError::PermissionDenied(
                "team-routines directory must be a regular directory".to_owned(),
            )
        } else {
            ScheduleError::Internal(format!("inspect team-routines dir: {e}"))
        }
    })? {
        return Ok(goat2_contracts::TeamRoutinesListResult::default());
    }
    let entries = std::fs::read_dir(dir)
        .map_err(|e| ScheduleError::Internal(format!("read team-routines dir: {e}")))?;
    let mut file_names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| team_routine_stem_and_rank(name).is_some())
        .collect();
    file_names.sort_by(|a, b| {
        let ka = team_routine_stem_and_rank(a);
        let kb = team_routine_stem_and_rank(b);
        ka.cmp(&kb).then_with(|| a.cmp(b))
    });

    let mut routines = Vec::new();
    let mut issues = Vec::new();
    if file_names.len() > MAX_TEAM_ROUTINE_FILES {
        issues.push(goat2_contracts::TeamRoutineParseIssue {
            file: "team-routines".to_owned(),
            error: format!(
                "only the first {MAX_TEAM_ROUTINE_FILES} team routine files were inspected"
            ),
        });
        file_names.truncate(MAX_TEAM_ROUTINE_FILES);
    }

    let mut seen_toml_stems = HashSet::new();
    let mut seen_ids = HashSet::new();
    for file in file_names {
        let Some((stem, rank)) = team_routine_stem_and_rank(&file) else {
            continue;
        };
        if rank == 0 {
            seen_toml_stems.insert(stem.to_owned());
        } else if seen_toml_stems.contains(stem) {
            issues.push(goat2_contracts::TeamRoutineParseIssue {
                file,
                error: "duplicate routine file shadowed by .toml definition".to_owned(),
            });
            continue;
        }
        let raw = match goat2_host_kit::durable_fs::read_confined_utf8_file(
            dir,
            &file,
            MAX_TEAM_ROUTINE_FILE_BYTES,
        ) {
            Ok(raw) => raw,
            Err(err) => {
                issues.push(goat2_contracts::TeamRoutineParseIssue {
                    file,
                    error: sanitize_read_error(&err).to_owned(),
                });
                continue;
            }
        };
        match parse_team_routine_str(&raw) {
            Ok(spec) => {
                if spec.id != stem {
                    issues.push(goat2_contracts::TeamRoutineParseIssue {
                        file,
                        error: "routine id does not match file name".to_owned(),
                    });
                    continue;
                }
                if !seen_ids.insert(spec.id.clone()) {
                    issues.push(goat2_contracts::TeamRoutineParseIssue {
                        file,
                        error: "duplicate routine file shadowed by .toml definition".to_owned(),
                    });
                    continue;
                }
                routines.push(spec_to_wire_view(spec, Some(file)));
            }
            Err(err) => issues.push(goat2_contracts::TeamRoutineParseIssue {
                file,
                error: sanitize_issue_message(&err.to_string()),
            }),
        }
    }
    routines.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(goat2_contracts::TeamRoutinesListResult { routines, issues })
}

fn spec_to_wire_view(
    spec: TeamRoutineSpec,
    source_file: Option<String>,
) -> goat2_contracts::TeamRoutineView {
    let steps = spec
        .steps
        .into_iter()
        .map(|step| goat2_contracts::TeamRoutineStepView {
            id: step.id,
            bot_id: step.bot_id,
            prompt: step.prompt,
            depends_on: step.depends_on,
            gate_script: step.gate_script,
            gate_timeout_ms: step.gate_timeout_ms.and_then(|ms| u32::try_from(ms).ok()),
            on_failure: match step.on_failure {
                StepFailurePolicy::Abort => goat2_contracts::TeamRoutineStepFailurePolicy::Abort,
                StepFailurePolicy::SkipDependents => {
                    goat2_contracts::TeamRoutineStepFailurePolicy::SkipDependents
                }
                StepFailurePolicy::Continue => {
                    goat2_contracts::TeamRoutineStepFailurePolicy::Continue
                }
            },
            timeout_ms: step.timeout_ms.and_then(|ms| u32::try_from(ms).ok()),
        })
        .collect();
    goat2_contracts::TeamRoutineView {
        id: spec.id,
        name: spec.name,
        enabled: spec.enabled,
        schedule: spec.schedule.into(),
        gate_script: spec.gate_script,
        gate_timeout_ms: spec.gate_timeout_ms.and_then(|ms| u32::try_from(ms).ok()),
        max_parallel_steps: u32::try_from(spec.max_parallel_steps).unwrap_or(u32::MAX),
        steps,
        source_file,
    }
}

/// Resolves an inline (`goat-team-routine/v1\n...`) or referenced (`team-routine:<id>`) team
/// routine from a scheduled task's prompt, if present.
pub fn resolve_team_routine_from_prompt(
    data_dir: &Path,
    prompt: &str,
) -> Result<Option<TeamRoutineSpec>, ScheduleError> {
    let trimmed = prompt.trim();
    if let Some(body) = trimmed.strip_prefix(TEAM_ROUTINE_INLINE_PREFIX) {
        return parse_team_routine_str(body).map(Some);
    }
    if let Some(raw_id) = trimmed.strip_prefix(TEAM_ROUTINE_REF_PREFIX) {
        let id = raw_id.trim();
        if !is_safe_id(id) {
            return Err(ScheduleError::InvalidRequest(format!(
                "invalid team routine reference '{id}'"
            )));
        }
        let dir = data_dir.join("team-routines");
        if !goat2_host_kit::durable_fs::ensure_regular_dir_nofollow(&dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidInput {
                ScheduleError::PermissionDenied(
                    "team-routines directory must be a regular directory".to_owned(),
                )
            } else {
                ScheduleError::Internal(format!("inspect team-routines dir: {e}"))
            }
        })? {
            return Err(ScheduleError::NotFound(format!(
                "team routine '{id}' not found"
            )));
        }
        for ext in ["toml", "json"] {
            let file_name = format!("{id}.{ext}");
            let raw = match goat2_host_kit::durable_fs::read_confined_utf8_file(
                &dir,
                &file_name,
                MAX_TEAM_ROUTINE_FILE_BYTES,
            ) {
                Ok(raw) => raw,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {
                    return Err(ScheduleError::PermissionDenied(
                        sanitize_read_error(&err).to_owned(),
                    ));
                }
                Err(err) => {
                    return Err(ScheduleError::InvalidRequest(
                        sanitize_read_error(&err).to_owned(),
                    ));
                }
            };
            let spec = parse_team_routine_str(&raw)?;
            if spec.id != id {
                return Err(ScheduleError::InvalidRequest(format!(
                    "team routine file '{id}.{ext}' declares mismatched id '{}'",
                    spec.id
                )));
            }
            return Ok(Some(spec));
        }
        return Err(ScheduleError::NotFound(format!(
            "team routine '{id}' not found"
        )));
    }
    Ok(None)
}
