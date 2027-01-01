use crate::{
    Settings,
    config::{atomic_write, no_symlinks},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct JobRun {
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem_identity: Option<crate::tray::ProblemIdentity>,
}

#[derive(Serialize)]
pub struct JobStatus {
    pub last_run: Option<JobRun>,
    pub current_error: Option<String>,
    pub helper_update_error: Option<String>,
    pub desktop_update_error: Option<String>,
    pub pending_desktop_update: Option<String>,
    pub background_error: Option<String>,
}

#[derive(Debug, Default)]
pub struct SyncActivity {
    pub completed: usize,
    pub failed: usize,
    pub incomplete: usize,
}

fn history_path(settings: &Settings) -> PathBuf {
    settings
        .state_dir
        .join(&settings.machine)
        .join("sync-history.json")
}

fn now() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

pub(crate) fn start(settings: &Settings) -> Result<JobRun> {
    let run = JobRun {
        started_at: now()?,
        ..JobRun::default()
    };
    store(settings, &run)?;
    Ok(run)
}

fn store(settings: &Settings, run: &JobRun) -> Result<()> {
    atomic_write(
        &settings
            .state_dir
            .join(&settings.machine)
            .join("last-sync.json"),
        &serde_json::to_vec(run)?,
    )
}

pub(crate) fn finish(settings: &Settings, mut run: JobRun, error: Option<&str>) -> Result<()> {
    run.finished_at = Some(now()?);
    run.error = error.map(str::to_owned);
    store(settings, &run)?;
    let path = history_path(settings);
    no_symlinks(&path)?;
    let mut history: Vec<JobRun> = if path.try_exists()? {
        serde_json::from_slice(&fs::read(&path)?)?
    } else {
        vec![]
    };
    history.push(run);
    if history.len() > 64 {
        history.drain(..history.len() - 64);
    }
    atomic_write(&path, &serde_json::to_vec(&history)?)
}

/// Summarize the last ten recorded syncs without returning timestamps or error text.
pub fn recent_sync_activity(settings: &Settings) -> Result<SyncActivity> {
    const HISTORY_LIMIT: u64 = 1024 * 1024;
    settings.validate()?;
    let path = history_path(settings);
    no_symlinks(&path)?;
    let mut activity = SyncActivity::default();
    if path.try_exists()? {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(HISTORY_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= HISTORY_LIMIT,
            "Sync history is too large"
        );
        let runs: Vec<JobRun> = serde_json::from_slice(&bytes)?;
        for run in runs.iter().rev().take(10) {
            if run.error.is_some() {
                activity.failed += 1;
            } else if run.finished_at.is_some() {
                activity.completed += 1;
            } else {
                activity.incomplete += 1;
            }
        }
    }
    Ok(activity)
}

/// launchd appends every run's output to these logs and never trims them.
const LOG_ROTATE_BYTES: u64 = 1024 * 1024;

/// Keeps one previous log per file, so each log is bounded at twice the limit. Renaming is safe
/// while launchd holds this run's descriptor: the next run opens a new file at the same path.
pub(crate) fn rotate_logs(settings: &Settings) -> Result<()> {
    let state = settings.state_dir.join(&settings.machine);
    for filename in ["sync.stdout.log", "sync.stderr.log"] {
        let path = state.join(filename);
        no_symlinks(&path)?;
        if path.try_exists()? && fs::metadata(&path)?.len() >= LOG_ROTATE_BYTES {
            fs::rename(&path, state.join(format!("{filename}.1")))
                .with_context(|| format!("Rotate {filename}"))?;
        }
    }
    Ok(())
}

fn read_tail(path: &Path) -> Result<String> {
    no_symlinks(path)?;
    if !path.try_exists()? {
        return Ok(String::new());
    }
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(65_536)))?;
    let mut bytes = Vec::new();
    file.take(65_536).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn job_status(settings: &Settings) -> Result<JobStatus> {
    settings.validate()?;
    let state = settings.state_dir.join(&settings.machine);
    let path = state.join("last-sync.json");
    no_symlinks(&path)?;
    let last_run = if path.try_exists()? {
        Some(serde_json::from_slice(&fs::read(path)?)?)
    } else {
        None
    };
    let sync_error = crate::notifications::current_error(settings, "notification.json")?;
    let stuck_error =
        crate::notifications::current_error(settings, crate::background::STUCK_SYNC_LEDGER)?;
    let current_error = match (stuck_error, sync_error) {
        (Some(stuck), Some(sync)) => Some(format!("{stuck}; {sync}")),
        (Some(stuck), None) => Some(stuck),
        (None, sync) => sync,
    };
    Ok(JobStatus {
        background_error: crate::tray::problem(settings)?.map(|problem| problem.message),
        last_run,
        current_error,
        helper_update_error: crate::notifications::current_error(
            settings,
            "helper-update-notification.json",
        )?,
        desktop_update_error: crate::notifications::current_error(
            settings,
            "desktop-update-notification.json",
        )?,
        #[cfg(target_os = "macos")]
        pending_desktop_update: crate::updates::pending_desktop_update(
            settings,
            env!("CARGO_PKG_VERSION"),
        ),
        #[cfg(not(target_os = "macos"))]
        pending_desktop_update: None,
    })
}

/// Recent background activity, up to 128 KiB. It is separate from [`job_status`] because every
/// workspace refresh needs the status, while only the Activity screen shows the log.
pub fn job_log(settings: &Settings) -> Result<String> {
    settings.validate()?;
    let state = settings.state_dir.join(&settings.machine);
    let history = history_path(settings);
    no_symlinks(&history)?;
    let mut log = if history.try_exists()? {
        let runs: Vec<JobRun> = serde_json::from_slice(&fs::read(history)?)?;
        runs.iter()
            .map(|r| {
                format!(
                    "{}: {}\n",
                    r.started_at,
                    r.error.as_deref().unwrap_or("Sync succeeded")
                )
            })
            .collect()
    } else {
        String::new()
    };
    if let Some(migration) = crate::tray::migration_log(settings)? {
        log.push_str(&migration);
    }
    for filename in ["sync.stdout.log", "sync.stderr.log"] {
        let tail = read_tail(&state.join(filename))?;
        if !tail.is_empty() {
            log.push_str(&format!("{filename} (last 64 KiB)\n{tail}\n"));
        }
    }
    Ok(log)
}

/// Bundled sibling first, then a standalone CLI on PATH. Missing helpers are explicit errors.
pub fn detect_helper(executable: &Path, search_path: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    let filename = if cfg!(windows) {
        "ratatoskr.exe"
    } else {
        "ratatoskr"
    };
    let mut candidates = vec![executable.with_file_name(filename)];
    if let Some(paths) = search_path {
        candidates.extend(
            std::env::split_paths(paths)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(filename)),
        );
    }
    for candidate in candidates {
        if !candidate.try_exists()? {
            continue;
        }
        let metadata = fs::metadata(&candidate)
            .with_context(|| format!("Inspect helper {}", candidate.display()))?;
        if !metadata.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                continue;
            }
        }
        let path = candidate.canonicalize()?;
        ensure!(path.is_absolute(), "Helper path must be absolute");
        return Ok(path);
    }
    anyhow::bail!(
        "No bundled or standalone ratatoskr helper found. Install the CLI or use a packaged desktop build."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_sync_activity_counts_only_the_latest_ten_records_and_caps_input() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let settings = Settings {
            source: root.join("source"),
            state_dir: root.join("state"),
            machine: "test".into(),
            ..Default::default()
        };
        fs::create_dir(&settings.source).unwrap();
        let history = history_path(&settings);
        assert_eq!(recent_sync_activity(&settings).unwrap().completed, 0);

        let mut runs = vec![
            JobRun {
                error: Some("older failure".into()),
                ..JobRun::default()
            };
            4
        ];
        runs.extend(vec![
            JobRun {
                finished_at: Some(123),
                ..JobRun::default()
            };
            8
        ]);
        runs.push(JobRun {
            error: Some("could include private paths or output".into()),
            ..JobRun::default()
        });
        runs.push(JobRun::default());
        atomic_write(&history, &serde_json::to_vec(&runs).unwrap()).unwrap();

        let activity = recent_sync_activity(&settings).unwrap();
        assert_eq!(
            (activity.completed, activity.failed, activity.incomplete),
            (8, 1, 1)
        );

        atomic_write(&history, &vec![b' '; 1024 * 1024 + 1]).unwrap();
        assert!(
            recent_sync_activity(&settings)
                .unwrap_err()
                .to_string()
                .contains("too large")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn job_status_exposes_the_helper_hint_and_survives_invalid_ledger() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let settings = Settings {
            source: root.join("source"),
            state_dir: root.join("state"),
            machine: "test".into(),
            ..Default::default()
        };
        fs::create_dir(&settings.source).unwrap();
        let path = settings.state_dir.join("test/desktop-update-watchdog.json");
        let ledger = serde_json::json!({
            "helper_checks": {
                "settings": settings.updates,
                "since": "2026-11-08T12:00:00+01:00",
                "pending": "999.0.0"
            }
        });
        assert_eq!(job_status(&settings).unwrap().pending_desktop_update, None);
        atomic_write(&path, &serde_json::to_vec(&ledger).unwrap()).unwrap();
        assert_eq!(
            job_status(&settings)
                .unwrap()
                .pending_desktop_update
                .as_deref(),
            Some("999.0.0")
        );
        atomic_write(&path, b"broken").unwrap();
        crate::updates::report_outcome(
            &settings,
            Some("Desktop update monitoring failed: invalid ledger"),
            crate::updates::UpdateKind::Desktop,
        )
        .unwrap();
        let status = job_status(&settings).unwrap();
        assert_eq!(status.pending_desktop_update, None);
        assert_eq!(
            status.desktop_update_error.as_deref(),
            Some("Desktop update monitoring failed: invalid ledger")
        );
    }

    #[test]
    fn logs_rotate_at_the_limit_and_keep_one_previous_file() {
        let temp = tempfile::tempdir().unwrap();
        let settings = Settings {
            state_dir: temp.path().canonicalize().unwrap(),
            machine: "test".into(),
            ..Default::default()
        };
        let state = settings.state_dir.join("test");
        fs::create_dir_all(&state).unwrap();
        // Absent logs are fine, because a desktop-only install never creates them.
        rotate_logs(&settings).unwrap();
        let log = state.join("sync.stdout.log");
        fs::write(&log, "small").unwrap();
        rotate_logs(&settings).unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap(), "small");
        let limit = usize::try_from(LOG_ROTATE_BYTES).unwrap();
        fs::write(&log, vec![b'a'; limit]).unwrap();
        rotate_logs(&settings).unwrap();
        assert!(!log.exists());
        assert_eq!(
            fs::metadata(state.join("sync.stdout.log.1")).unwrap().len(),
            LOG_ROTATE_BYTES
        );
        fs::write(&log, vec![b'b'; limit]).unwrap();
        rotate_logs(&settings).unwrap();
        assert_eq!(fs::read(state.join("sync.stdout.log.1")).unwrap()[0], b'b');
    }
}
