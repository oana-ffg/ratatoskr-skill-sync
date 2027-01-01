use crate::{
    Settings,
    config::{identifier, no_symlinks},
    jobs,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Separate deduplicated ledger for stuck-sync alerts so they never collide with `notification.json`
/// or Windows tray toasts, and survive a killed or restarted process until a sync completes.
pub(crate) const STUCK_SYNC_LEDGER: &str = "stuck-sync-notification.json";

/// Generous above the 5-minute network Git limit and update checks so slow connections do not
/// false-alarm, while a sync blocked on a local disk or OS permission prompt still alerts promptly.
pub(crate) const STUCK_SYNC_LIMIT: Duration = Duration::from_secs(900);
pub(crate) const STUCK_SYNC_MESSAGE: &str =
    "Sync is still running after 15 minutes and may be stuck";

type SharedFallback = Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;

fn open_bounded_log(directory: &Path, filename: &str) -> Result<fs::File> {
    let path = directory.join(filename);
    no_symlinks(&path)?;
    if path.try_exists()? && fs::metadata(&path)?.len() > 262_144 {
        let bytes = fs::read(&path)?;
        crate::config::atomic_write(&path, &bytes[bytes.len().saturating_sub(65_536)..])?;
    }
    Ok(fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?)
}

/// Tray runs own `sync.stderr.log` directly (GUI builds on Windows have no stderr console).
/// CLI runs rely on `eprintln!` alone so launchd's open `StandardErrorPath` descriptor is never
/// replaced or duplicated.
fn log_watchdog_error(settings: &Settings, tray_mode: bool, line: &str) {
    if !tray_mode {
        eprintln!("Ratatoskr: {line}");
        return;
    }
    let result = (|| -> Result<()> {
        let directory = settings.state_dir.join(&settings.machine);
        no_symlinks(&directory)?;
        fs::create_dir_all(&directory)?;
        let mut file = open_bounded_log(&directory, "sync.stderr.log")?;
        writeln!(
            file,
            "{} Ratatoskr: {line}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z")
        )?;
        file.flush()?;
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!("Ratatoskr: {line} (and could not write sync.stderr.log: {error:#})");
    }
}

/// In tray mode, route `AlertSettings::System` through the tray's native toast callback rather
/// than spawning a separate PowerShell toast with a different application identity.
fn tray_stuck_settings(settings: &Settings, has_fallback: bool) -> Settings {
    let mut adjusted = settings.clone();
    if has_fallback && matches!(adjusted.alert, Some(crate::AlertSettings::System)) {
        adjusted.alert = None;
        adjusted.alert_command.clear();
    }
    adjusted
}

/// Alerts on [`STUCK_SYNC_LEDGER`] if a sync blocks past the limit (for example on a macOS
/// permission dialog or unresponsive external volume where no second scheduled tick starts).
/// Normal fast runs never write to disk or acquire notification locks.
pub struct SyncWatchdog {
    settings: Settings,
    tray_mode: bool,
    done: Arc<(Mutex<bool>, Condvar)>,
    fired: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SyncWatchdog {
    pub(crate) fn start(settings: Settings, limit: Duration) -> Self {
        Self::start_with_fallback(settings, limit, false, None)
    }

    pub(crate) fn start_with_fallback(
        settings: Settings,
        limit: Duration,
        tray_mode: bool,
        fallback: Option<SharedFallback>,
    ) -> Self {
        let settings = if tray_mode {
            tray_stuck_settings(&settings, fallback.is_some())
        } else {
            settings
        };
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let fired = Arc::new(AtomicBool::new(false));
        let done_bg = Arc::clone(&done);
        let fired_bg = Arc::clone(&fired);
        let thread_settings = settings.clone();
        let handle = match std::thread::Builder::new()
            .name("ratatoskr-sync-watchdog".into())
            .spawn(move || {
                let (lock, cvar) = &*done_bg;
                let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut deadline = Instant::now() + limit;
                loop {
                    if *finished {
                        return;
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        drop(finished);
                        fired_bg.store(true, Ordering::Release);
                        let mut deliver = |message: &str| {
                            fallback
                                .as_ref()
                                .map_or(Ok(()), |callback| callback(message))
                        };
                        let route = fallback
                            .as_ref()
                            .map(|_| &mut deliver as crate::notifications::FallbackAlert<'_>);
                        if let Err(error) = crate::notifications::outcome_for_with_fallback(
                            &thread_settings,
                            Some(STUCK_SYNC_MESSAGE),
                            STUCK_SYNC_LEDGER,
                            route,
                        ) {
                            log_watchdog_error(
                                &thread_settings,
                                tray_mode,
                                &format!("stuck-sync alert failed: {error:#}"),
                            );
                        }
                        finished = lock.lock().unwrap_or_else(|e| e.into_inner());
                        if *finished {
                            return;
                        }
                        deadline = Instant::now() + limit;
                        continue;
                    }
                    let (guard, _) = cvar
                        .wait_timeout(finished, remaining)
                        .unwrap_or_else(|e| e.into_inner());
                    finished = guard;
                }
            }) {
            Ok(handle) => Some(handle),
            Err(error) => {
                log_watchdog_error(
                    &settings,
                    tray_mode,
                    &format!("could not start stuck-sync watchdog: {error}"),
                );
                None
            }
        };
        Self {
            settings,
            tray_mode,
            done,
            fired,
            handle,
        }
    }

    /// Stop and join the watchdog before the caller records its final notification outcome.
    /// Returns whether the watchdog fired at least once during this run.
    pub fn finish(mut self) -> bool {
        self.stop();
        self.fired.load(Ordering::Acquire)
    }

    fn stop(&mut self) {
        let (lock, cvar) = &*self.done;
        let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
        *finished = true;
        cvar.notify_all();
        drop(finished);
        if let Some(handle) = self.handle.take()
            && handle.join().is_err()
        {
            log_watchdog_error(
                &self.settings,
                self.tray_mode,
                "stuck-sync watchdog thread panicked",
            );
        }
    }
}

impl Drop for SyncWatchdog {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Clear and remove the persisted stuck-sync ledger once a sync completes. When the sync
/// succeeded, sends a recovery alert if a stuck alert was previously delivered (even from an
/// earlier killed process). When the sync failed with a concrete error, removes the ledger
/// silently so the main sync ledger reports the actual error and a later hang can alert again.
pub(crate) fn clear_stuck_sync(
    settings: &Settings,
    succeeded: bool,
    fallback: Option<crate::notifications::FallbackAlert<'_>>,
) -> Result<()> {
    if !crate::notifications::has_ledger(settings, STUCK_SYNC_LEDGER)? {
        return Ok(());
    }
    if succeeded {
        let adjusted = tray_stuck_settings(settings, fallback.is_some());
        crate::notifications::recover_and_remove_with_fallback(
            &adjusted,
            STUCK_SYNC_LEDGER,
            fallback,
        )
    } else {
        crate::notifications::clear_silently(settings, STUCK_SYNC_LEDGER)
    }
}

/// Clear any persisted stuck-sync alert from the tray when a guarded `load` unblocks cleanly but
/// no sync runs (for example during startup or when background sync is paused). Does nothing while
/// another sync holds `sync.lock`.
pub fn clear_tray_stuck_sync(
    settings: &Settings,
    fallback_toast: impl Fn(&str) -> Result<()>,
) -> Result<()> {
    let Some(_lock) = crate::config::try_operation_lock(settings, "sync.lock")? else {
        return Ok(());
    };
    let mut deliver = |message: &str| fallback_toast(message);
    clear_stuck_sync(settings, true, Some(&mut deliver))
}

/// Parse settings without touching `settings.source`, so callers can still reach the state
/// directory and notification ledgers even when an external source drive is missing or blocked.
fn parse_diagnostics_settings(config: &Path) -> Result<Settings> {
    no_symlinks(config)?;
    let settings: Settings = toml::from_str(&fs::read_to_string(config)?)?;
    identifier(&settings.machine)?;
    ensure!(
        settings.state_dir.is_absolute(),
        "State directory must be absolute"
    );
    no_symlinks(&settings.state_dir)?;
    ensure!(
        !crate::config::overlaps(&settings.source, &settings.state_dir),
        "Source and state directories must not overlap"
    );
    Ok(settings)
}

fn watchdog_settings(config: &Path) -> Option<Settings> {
    let settings = parse_diagnostics_settings(config).ok()?;
    if let Some(alert) = &settings.alert {
        alert.validate().ok()?;
    }
    Some(settings)
}

/// Start a stuck-sync watchdog for the desktop tray before it calls `load(config)`.
/// When no explicit alert route is configured (or System is selected), uses `fallback_toast`.
pub fn watch_tray_sync(
    config: &Path,
    fallback_toast: impl Fn(&str) -> Result<()> + Send + Sync + 'static,
) -> Option<SyncWatchdog> {
    let settings = watchdog_settings(config)?;
    Some(SyncWatchdog::start_with_fallback(
        settings,
        STUCK_SYNC_LIMIT,
        true,
        Some(Arc::new(fallback_toast)),
    ))
}

/// Load configuration and run `sync`, starting the stuck-sync watchdog before `load` touches the
/// content source checkout.
pub fn sync_config(config: &Path) -> Result<crate::Plan> {
    sync_config_with(
        config,
        STUCK_SYNC_LIMIT,
        crate::load,
        crate::git::sync_with_watchdog,
    )
}

fn sync_config_with(
    config: &Path,
    limit: Duration,
    loader: impl FnOnce(&Path) -> Result<Settings>,
    runner: impl FnOnce(&Settings, Option<SyncWatchdog>) -> Result<crate::Plan>,
) -> Result<crate::Plan> {
    let pre_settings = watchdog_settings(config);
    let watchdog = pre_settings
        .as_ref()
        .map(|settings| SyncWatchdog::start(settings.clone(), limit));
    match loader(config) {
        Ok(settings) => runner(&settings, watchdog),
        Err(error) => {
            let alerted = watchdog.is_some_and(SyncWatchdog::finish);
            if let Some(settings) = &pre_settings {
                // Never disturb another active sync's stuck-sync ledger.
                let lock = match crate::config::try_operation_lock(settings, "sync.lock") {
                    Ok(Some(lock)) => lock,
                    Ok(None) => return Err(error),
                    Err(lock_error) => {
                        return Err(error.context(format!(
                            "Could not check sync.lock after load failure: {lock_error:#}"
                        )));
                    }
                };
                let has_stuck =
                    match crate::notifications::has_pending_state(settings, STUCK_SYNC_LEDGER) {
                        Ok(pending) => pending,
                        Err(ledger_error) => {
                            return Err(error.context(format!(
                                "Could not inspect stuck-sync ledger: {ledger_error:#}"
                            )));
                        }
                    };
                if alerted || has_stuck {
                    let message = format!("Sync failed: {error:#}");
                    if let Err(notification) =
                        crate::notifications::outcome(settings, Some(&message))
                    {
                        return Err(
                            error.context(format!("Sync alert delivery failed: {notification:#}"))
                        );
                    }
                    if let Err(clear_error) = clear_stuck_sync(settings, false, None) {
                        log_watchdog_error(
                            settings,
                            false,
                            &format!("clear stuck-sync ledger failed: {clear_error:#}"),
                        );
                    }
                }
                drop(lock);
            }
            Err(error)
        }
    }
}

fn diagnostics(config: &Path) -> Result<Settings> {
    ensure!(
        config.is_absolute(),
        "Background config path must be absolute"
    );
    no_symlinks(config)?;
    // Parsing separately lets a missing checkout/invalid update setting still
    // reach the existing job ledger. Never use an unvalidated path or machine ID.
    if let Ok(settings) = parse_diagnostics_settings(config) {
        return Ok(settings);
    }
    // Malformed/unreadable configuration cannot tell us its state directory.
    // Keep a separate bootstrap ledger beside that exact config, never in CWD.
    let mut directory = config.as_os_str().to_owned();
    directory.push(".diagnostics");
    Ok(Settings {
        state_dir: PathBuf::from(directory),
        machine: "startup".into(),
        ..Settings::default()
    })
}

/// Direct core entry point for tray runs. Logs use owned file handles, never process-wide stdout
/// redirection inside a multithreaded desktop application. Accepts an optional already-running
/// stuck-sync watchdog (started before the tray's own `load`) and a native toast fallback for
/// default/System tray installations. None means `sync.lock` was busy; no run was started.
pub fn recorded_sync(
    config: &Path,
    watchdog: Option<SyncWatchdog>,
    fallback_toast: impl Fn(&str) -> Result<()> + Send + Sync + 'static,
) -> Result<Option<crate::Plan>> {
    recorded_sync_with(
        config,
        STUCK_SYNC_LIMIT,
        watchdog,
        Some(Arc::new(fallback_toast)),
        crate::load,
    )
}

fn recorded_sync_with(
    config: &Path,
    limit: Duration,
    watchdog: Option<SyncWatchdog>,
    fallback: Option<SharedFallback>,
    loader: impl FnOnce(&Path) -> Result<Settings>,
) -> Result<Option<crate::Plan>> {
    let diagnostics = diagnostics(config)?;
    let directory = diagnostics.state_dir.join(&diagnostics.machine);
    no_symlinks(&directory)?;
    fs::create_dir_all(&directory)?;
    let mut stdout =
        open_bounded_log(&directory, "sync.stdout.log").context("Open background output log")?;
    let mut stderr =
        open_bounded_log(&directory, "sync.stderr.log").context("Open background error log")?;
    let pre_settings = watchdog_settings(config);
    let watchdog = watchdog.or_else(|| {
        pre_settings.as_ref().map(|settings| {
            SyncWatchdog::start_with_fallback(settings.clone(), limit, true, fallback.clone())
        })
    });
    let result = (|| {
        let settings = match loader(config) {
            Ok(settings) => settings,
            Err(error) => {
                let _ = watchdog.is_some_and(SyncWatchdog::finish);
                let Some(_lock) = crate::config::try_operation_lock(&diagnostics, "sync.lock")?
                else {
                    return Ok(None);
                };
                let mut run = jobs::start(&diagnostics)?;
                let problem = crate::tray::Problem::from_error("Sync", &error);
                if let Some(alert_settings) = &pre_settings
                    && let Err(clear_error) = clear_stuck_sync(alert_settings, false, None)
                {
                    writeln!(
                        stderr,
                        "{} Ratatoskr: clear stuck-sync ledger failed: {clear_error:#}",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z")
                    )?;
                }
                run.problem_identity = Some(problem.identity.clone());
                jobs::finish(&diagnostics, run, Some(&problem.message))?;
                return Err(problem.into());
            }
        };
        let mut deliver = |message: &str| {
            fallback
                .as_ref()
                .map_or(Ok(()), |callback| callback(message))
        };
        let route = fallback
            .as_ref()
            .map(|_| &mut deliver as crate::notifications::FallbackAlert<'_>);
        crate::git::sync_in_process_with_watchdog(&settings, watchdog, route)
    })();
    match &result {
        Ok(Some(plan)) => writeln!(stdout, "{}", serde_json::to_string(plan)?)?,
        Ok(None) => (),
        Err(error) => writeln!(
            stderr,
            "{} {error:#}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z")
        )?,
    }
    stdout.flush()?;
    stderr.flush()?;
    result
}

/// Configuration errors still have a safe bootstrap ledger beside the config.
pub fn record_background_problem(
    config: &Path,
    error: Option<&crate::tray::Problem>,
) -> Result<()> {
    let diagnostics = diagnostics(config)?;
    crate::tray::record_problem(&diagnostics, error)
}
/// Independent jobs keep independent notification identities and recoveries.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationKind {
    Sync,
    Migration,
    DesktopUpdate,
    Notifications,
    Login,
    Restart,
    Preferences,
}
impl NotificationKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sync => "Sync",
            Self::Migration => "Task migration",
            Self::DesktopUpdate => "Desktop update",
            Self::Notifications => "Notifications",
            Self::Login => "Open at login",
            Self::Restart => "Restart",
            Self::Preferences => "Sync settings",
        }
    }
}
#[derive(Default, serde::Deserialize, serde::Serialize)]
struct NotificationLedger {
    problems: std::collections::BTreeMap<NotificationKind, crate::tray::NotificationState>,
    last_problem_toast: Option<u64>,
}
fn notification_path(settings: &Settings) -> PathBuf {
    settings
        .state_dir
        .join(&settings.machine)
        .join("tray-notification.json")
}
fn load_notifications(settings: &Settings) -> Result<NotificationLedger> {
    let path = notification_path(settings);
    no_symlinks(&path)?;
    Ok(if path.try_exists()? {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        NotificationLedger::default()
    })
}
fn store_notifications(settings: &Settings, state: &NotificationLedger) -> Result<()> {
    crate::config::atomic_write(&notification_path(settings), &serde_json::to_vec(state)?)
}

/// Delivery remains deduplicated in memory while failed ledger writes retry.
#[derive(Default)]
pub struct BackgroundNotifications {
    context: Option<PathBuf>,
    state: NotificationLedger,
    dirty: bool,
}
impl BackgroundNotifications {
    pub fn outcome(
        &mut self,
        config: &Path,
        outcomes: &[(NotificationKind, Option<&crate::tray::Problem>)],
        send: impl FnMut(NotificationKind, &str, bool) -> Result<()>,
    ) -> Result<()> {
        let settings = diagnostics(config)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        self.outcome_with(&settings, now, outcomes, send, |state| {
            store_notifications(&settings, state).context("Persist tray notification ledger")
        })
    }
    fn outcome_with(
        &mut self,
        settings: &Settings,
        now: u64,
        outcomes: &[(NotificationKind, Option<&crate::tray::Problem>)],
        mut send: impl FnMut(NotificationKind, &str, bool) -> Result<()>,
        persist: impl FnOnce(&NotificationLedger) -> Result<()>,
    ) -> Result<()> {
        let context = settings.state_dir.join(&settings.machine);
        if self.context.as_ref() != Some(&context) {
            self.context = Some(context);
            self.state = NotificationLedger::default();
            self.dirty = false;
            // Return the read error, then keep a memory ledger so that error can
            // still be notified once even if the persistent ledger is broken.
            self.state = load_notifications(settings).context("Read tray notification ledger")?;
        }
        let mut errors = Vec::new();
        for (kind, error) in outcomes {
            let previous = self.state.problems.get(kind).cloned().unwrap_or_default();
            let mut next = previous.clone();
            let allow_problem = self
                .state
                .last_problem_toast
                .is_none_or(|last| now.saturating_sub(last) >= 3600);
            match next.deliver(*error, allow_problem, |message| {
                send(*kind, message, error.is_none())
            }) {
                Ok(true) => {
                    self.state.last_problem_toast = Some(now);
                    self.dirty = true;
                }
                Ok(false) => (),
                Err(error) => errors.push(format!("{} toast failed: {error:#}", kind.label())),
            }
            if next != previous {
                self.state.problems.insert(*kind, next);
                self.dirty = true;
            }
        }
        // A failed new toast must not prevent saving earlier delivered ones.
        if self.dirty {
            match persist(&self.state) {
                Ok(()) => self.dirty = false,
                Err(error) => errors.push(format!("{error:#}")),
            }
        }
        ensure!(errors.is_empty(), "{}", errors.join("; "));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::Problem;
    fn settings(root: &Path) -> Settings {
        Settings {
            state_dir: root.canonicalize().unwrap(),
            machine: "test".into(),
            ..Default::default()
        }
    }
    #[test]
    fn ten_distinct_failures_in_an_hour_send_one_problem_toast_and_one_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let settings = settings(temp.path());
        let mut controller = BackgroundNotifications::default();
        let mut messages = vec![];
        for (index, context) in [
            "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten",
        ]
        .into_iter()
        .enumerate()
        {
            let problem = Problem::message(context, format!("failure {index}"));
            controller
                .outcome_with(
                    &settings,
                    1000 + index as u64 * 60,
                    &[(NotificationKind::Sync, Some(&problem))],
                    |_, message, recovered| {
                        messages.push((message.to_owned(), recovered));
                        Ok(())
                    },
                    |state| store_notifications(&settings, state),
                )
                .unwrap();
        }
        assert_eq!(messages.len(), 1);
        // Restart cannot reset the shared one-hour cap, even for another source.
        let problem = Problem::message("Update", "new problem after restart");
        let mut controller = BackgroundNotifications::default();
        controller
            .outcome_with(
                &settings,
                2000,
                &[(NotificationKind::DesktopUpdate, Some(&problem))],
                |_, _, _| panic!("global cap survives restart"),
                |state| store_notifications(&settings, state),
            )
            .unwrap();
        controller
            .outcome_with(
                &settings,
                2001,
                &[(NotificationKind::Sync, None)],
                |_, message, recovered| {
                    messages.push((message.to_owned(), recovered));
                    Ok(())
                },
                |state| store_notifications(&settings, state),
            )
            .unwrap();
        assert_eq!(messages.len(), 2);
        assert!(messages[1].1);
        controller
            .outcome_with(
                &settings,
                2002,
                &[(NotificationKind::Sync, None)],
                |_, _, _| panic!("one recovery"),
                |state| store_notifications(&settings, state),
            )
            .unwrap();
        controller
            .outcome_with(
                &settings,
                4599,
                &[(NotificationKind::DesktopUpdate, Some(&problem))],
                |_, _, _| panic!("not one hour yet"),
                |state| store_notifications(&settings, state),
            )
            .unwrap();
        controller
            .outcome_with(
                &settings,
                4600,
                &[(NotificationKind::DesktopUpdate, Some(&problem))],
                |_, _, recovered| {
                    assert!(!recovered);
                    Ok(())
                },
                |state| store_notifications(&settings, state),
            )
            .unwrap();
        controller
            .outcome_with(
                &settings,
                9000,
                &[(NotificationKind::DesktopUpdate, Some(&problem))],
                |_, _, _| panic!("persistent same problem never repeats"),
                |state| store_notifications(&settings, state),
            )
            .unwrap();
    }
    #[test]
    fn volatile_pids_and_timings_do_not_produce_new_notifications_after_the_cap_expires() {
        let temp = tempfile::tempdir().unwrap();
        let settings = settings(temp.path());
        let mut controller = BackgroundNotifications::default();
        let mut messages = vec![];
        for (now, pid, timing) in [(1, 123, 12), (61, 456, 30), (7201, 987, 999)] {
            let error = anyhow::Error::new(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                format!("lock held by PID {pid} for {timing}ms at /tmp/{pid}"),
            ));
            let problem = Problem::from_error("Sync", &error);
            controller
                .outcome_with(
                    &settings,
                    now,
                    &[(NotificationKind::Sync, Some(&problem))],
                    |_, message, _| {
                        messages.push(message.to_owned());
                        Ok(())
                    },
                    |state| store_notifications(&settings, state),
                )
                .unwrap();
        }
        assert_eq!(messages.len(), 1);
    }
    #[test]
    fn failed_ledger_writes_keep_the_cap_and_dedupe_in_memory() {
        let temp = tempfile::tempdir().unwrap();
        let settings = settings(temp.path());
        let mut controller = BackgroundNotifications::default();
        let first = Problem::message("Sync", "offline");
        let second = Problem::message("Update", "update unavailable");
        let mut messages = vec![];
        for (kind, problem) in [
            (NotificationKind::Sync, Some(&first)),
            (NotificationKind::Sync, Some(&first)),
            (NotificationKind::DesktopUpdate, Some(&second)),
            (NotificationKind::Sync, None),
            (NotificationKind::Sync, None),
        ] {
            assert!(
                controller
                    .outcome_with(
                        &settings,
                        1000,
                        &[(kind, problem)],
                        |_, message, _| {
                            messages.push(message.to_owned());
                            Ok(())
                        },
                        |_| anyhow::bail!("ledger is read-only")
                    )
                    .is_err()
            );
        }
        assert_eq!(messages, ["offline", "Sync recovered"]);
        controller
            .outcome_with(
                &settings,
                1001,
                &[(NotificationKind::Sync, None)],
                |_, _, _| panic!("already delivered"),
                |state| store_notifications(&settings, state),
            )
            .unwrap();
        BackgroundNotifications::default()
            .outcome_with(
                &settings,
                1002,
                &[(NotificationKind::DesktopUpdate, Some(&second))],
                |_, _, _| panic!("persisted cap"),
                |state| store_notifications(&settings, state),
            )
            .unwrap();
    }
    #[test]
    fn failed_delivery_does_not_consume_the_cap_or_block_saving_a_prior_delivery() {
        let temp = tempfile::tempdir().unwrap();
        let settings = settings(temp.path());
        let mut controller = BackgroundNotifications::default();
        let problem = Problem::message("Sync", "offline");
        assert!(
            controller
                .outcome_with(
                    &settings,
                    1000,
                    &[(NotificationKind::Sync, Some(&problem))],
                    |_, _, _| anyhow::bail!("toast unavailable"),
                    |_| panic!("nothing delivered")
                )
                .is_err()
        );
        assert!(
            controller
                .outcome_with(
                    &settings,
                    1001,
                    &[(NotificationKind::Sync, Some(&problem))],
                    |_, _, _| Ok(()),
                    |_| anyhow::bail!("ledger unavailable")
                )
                .is_err()
        );
        let mut stored = false;
        assert!(
            controller
                .outcome_with(
                    &settings,
                    1002,
                    &[(NotificationKind::Sync, None)],
                    |_, _, _| anyhow::bail!("recovery unavailable"),
                    |state| {
                        stored = true;
                        store_notifications(&settings, state)
                    }
                )
                .is_err()
        );
        assert!(stored);
        BackgroundNotifications::default()
            .outcome_with(
                &settings,
                1003,
                &[(NotificationKind::Sync, Some(&problem))],
                |_, _, _| panic!("delivered error persisted"),
                |_| panic!("nothing changed"),
            )
            .unwrap();
    }

    fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        condition()
    }

    fn recorded_alerts(recorder: &Path) -> Vec<String> {
        if !recorder.exists() {
            return Vec::new();
        }
        let output = crate::process::command("git")
            .args([
                "config",
                "--file",
                &recorder.to_string_lossy(),
                "--get-all",
                "alerts.message",
            ])
            .output()
            .unwrap();
        if !output.status.success() {
            return Vec::new();
        }
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn sync_config_alerts_while_load_is_blocked_and_updates_on_load_error() {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let recorder = root.join("alerts.gitconfig");
        let config = root.join("config.toml");
        let settings = Settings {
            source: root.join("missing-volume"),
            state_dir: root.join("state"),
            machine: "test".into(),
            alert_command: vec![
                "git".into(),
                "config".into(),
                "--file".into(),
                recorder.to_string_lossy().into_owned(),
                "--add".into(),
                "alerts.message".into(),
            ],
            ..Default::default()
        };
        fs::write(&config, toml::to_string(&settings).unwrap()).unwrap();

        let error = sync_config_with(
            &config,
            Duration::from_millis(40),
            |_| {
                assert!(
                    wait_until(Duration::from_secs(5), || {
                        recorded_alerts(&recorder).len() == 1
                            && crate::notifications::current_error(&settings, STUCK_SYNC_LEDGER)
                                .ok()
                                .flatten()
                                .as_deref()
                                == Some(STUCK_SYNC_MESSAGE)
                    }),
                    "stuck-sync watchdog should fire while load() is blocked"
                );
                anyhow::bail!("volume unavailable")
            },
            |_, _| panic!("runner should not execute after load failure"),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("volume unavailable"));

        let messages = recorded_alerts(&recorder);
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages[0].contains(STUCK_SYNC_MESSAGE), "{messages:?}");
        assert!(
            messages[1].contains("Sync failed: volume unavailable"),
            "{messages:?}"
        );
        assert!(
            !settings
                .state_dir
                .join("test")
                .join(STUCK_SYNC_LEDGER)
                .exists()
        );
        assert_eq!(
            crate::notifications::current_error(&settings, "notification.json")
                .unwrap()
                .as_deref(),
            Some("Sync failed: volume unavailable")
        );

        // Seed a delivered stuck ledger as a killed hung CLI run leaves it. While another sync
        // holds sync.lock, a fast load failure must not erase it; once sync.lock is free, a fast
        // load failure must report the replacement error before removing the stuck ledger.
        crate::notifications::outcome_for(&settings, Some(STUCK_SYNC_MESSAGE), STUCK_SYNC_LEDGER)
            .unwrap();
        let active_lock = crate::config::operation_lock(&settings, "sync.lock").unwrap();
        assert!(
            sync_config_with(
                &config,
                Duration::from_secs(60),
                |_| anyhow::bail!("still missing while another sync runs"),
                |_, _| panic!("runner should not execute"),
            )
            .is_err()
        );
        assert_eq!(
            crate::notifications::current_error(&settings, STUCK_SYNC_LEDGER)
                .unwrap()
                .as_deref(),
            Some(STUCK_SYNC_MESSAGE)
        );
        drop(active_lock);

        assert!(
            sync_config_with(
                &config,
                Duration::from_secs(60),
                |_| anyhow::bail!("volume still missing after reboot"),
                |_, _| panic!("runner should not execute"),
            )
            .is_err()
        );
        assert!(
            !settings
                .state_dir
                .join("test")
                .join(STUCK_SYNC_LEDGER)
                .exists()
        );
        assert_eq!(
            crate::notifications::current_error(&settings, "notification.json")
                .unwrap()
                .as_deref(),
            Some("Sync failed: volume still missing after reboot")
        );
        assert!(
            recorded_alerts(&recorder)
                .last()
                .unwrap()
                .contains("Sync failed: volume still missing after reboot")
        );
    }

    #[test]
    fn stuck_sync_watchdog_retries_after_failed_alert_delivery() {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let settings = Settings {
            source: root.join("source"),
            state_dir: root.join("state"),
            machine: "test".into(),
            ..Default::default()
        };
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let delivered = Arc::new(Mutex::new(Vec::<String>::new()));
        let attempts_bg = Arc::clone(&attempts);
        let delivered_bg = Arc::clone(&delivered);
        let fallback: SharedFallback = Arc::new(move |message: &str| {
            let attempt = attempts_bg.fetch_add(1, Ordering::AcqRel);
            if attempt == 0 {
                anyhow::bail!("temporary alert route failure");
            }
            delivered_bg.lock().unwrap().push(message.to_owned());
            Ok(())
        });

        let watchdog = SyncWatchdog::start_with_fallback(
            settings.clone(),
            Duration::from_millis(40),
            true,
            Some(fallback),
        );
        assert!(
            wait_until(Duration::from_secs(5), || {
                delivered.lock().unwrap().len() == 1
            }),
            "watchdog should retry after first failure and deliver once"
        );
        std::thread::sleep(Duration::from_millis(100));
        assert!(watchdog.finish());
        assert_eq!(attempts.load(Ordering::Acquire), 2);
        let sent = delivered.lock().unwrap().clone();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].contains(STUCK_SYNC_MESSAGE), "{sent:?}");
        let stderr_log =
            fs::read_to_string(settings.state_dir.join("test/sync.stderr.log")).unwrap();
        assert!(
            stderr_log.contains("temporary alert route failure"),
            "{stderr_log}"
        );
    }

    #[test]
    fn recorded_sync_alerts_during_blocked_load_and_handles_busy_lock_and_killed_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let source = root.join("content");
        fs::create_dir_all(source.join("machines")).unwrap();
        fs::create_dir_all(source.join("skills/test")).unwrap();
        fs::write(source.join("skills/test/skill.toml"), "").unwrap();
        fs::write(
            source.join("harnesses.toml"),
            "[codex]\nskills_dir='skills'\nglobal_file='AGENTS.md'\n[codex.roots]\nmacos='{{af:home}}/.codex'\nwindows='{{af:home}}/.codex'\nlinux='{{af:home}}/.codex'\n",
        )
        .unwrap();
        fs::write(
            source.join("machines/test.toml"),
            "os='macos'\nmode='staging'\nharnesses=['codex']\n",
        )
        .unwrap();
        fs::write(
            source.join("skills/test/SKILL.md"),
            "---\nname: test\ndescription: Test sync\n---\nSynced content\n",
        )
        .unwrap();
        let remote = root.join("remote.git");
        fs::create_dir(&remote).unwrap();
        let run_git = |dir: &Path, args: &[&str]| {
            let status = crate::process::command("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        run_git(&remote, &["init", "--bare", "-b", "main"]);
        run_git(&source, &["init", "-b", "main"]);
        run_git(&source, &["config", "user.name", "Ratatoskr tests"]);
        run_git(&source, &["config", "user.email", "tests@localhost"]);
        run_git(&source, &["config", "commit.gpgsign", "false"]);
        run_git(&source, &["add", "."]);
        run_git(&source, &["commit", "-m", "Content"]);
        run_git(&source, &["remote", "add", "origin", "../remote.git"]);
        run_git(&source, &["push", "-u", "origin", "main"]);

        // Default Windows tray settings: no explicit alert or alert_command, using native fallback.
        let config = root.join("config.toml");
        let settings = Settings {
            source,
            state_dir: root.join("state"),
            machine: "test".into(),
            ..Default::default()
        };
        crate::save(&config, &settings).unwrap();

        let toasts = Arc::new(Mutex::new(Vec::<String>::new()));
        let make_fallback = |toasts: &Arc<Mutex<Vec<String>>>| -> SharedFallback {
            let toasts = Arc::clone(toasts);
            Arc::new(move |message: &str| {
                toasts.lock().unwrap().push(message.to_owned());
                Ok(())
            })
        };

        // 1. Blocked load fires fallback toast, then load fails and clears stuck ledger silently.
        assert!(
            recorded_sync_with(
                &config,
                Duration::from_millis(40),
                None,
                Some(make_fallback(&toasts)),
                |_| {
                    assert!(wait_until(Duration::from_secs(5), || {
                        toasts.lock().unwrap().len() == 1
                    }));
                    anyhow::bail!("source volume offline")
                },
            )
            .is_err()
        );
        assert_eq!(toasts.lock().unwrap().len(), 1);
        assert!(toasts.lock().unwrap()[0].contains(STUCK_SYNC_MESSAGE));
        assert_eq!(
            crate::notifications::current_error(&settings, STUCK_SYNC_LEDGER).unwrap(),
            None
        );

        // 2. Blocked load fires while sync.lock is held by another operation: returns Ok(None)
        // and leaves the persisted stuck-sync ledger intact (simulating a killed hung run too).
        let busy_lock = crate::config::operation_lock(&settings, "sync.lock").unwrap();
        let outcome = recorded_sync_with(
            &config,
            Duration::from_millis(40),
            None,
            Some(make_fallback(&toasts)),
            |_| {
                assert!(wait_until(Duration::from_secs(5), || {
                    toasts.lock().unwrap().len() == 2
                }));
                anyhow::bail!("blocked while busy")
            },
        )
        .unwrap();
        assert!(outcome.is_none());
        assert_eq!(
            crate::notifications::current_error(&settings, STUCK_SYNC_LEDGER)
                .unwrap()
                .as_deref(),
            Some(STUCK_SYNC_MESSAGE)
        );
        drop(busy_lock);

        // 3. Next clean tray sync (with a fresh process / no in-memory watchdog_fired flag) reads
        // the persisted stuck ledger, sends recovery, and clears delivered_error so a later hang
        // within 24 hours alerts again instead of being suppressed.
        let plan = recorded_sync_with(
            &config,
            Duration::from_secs(60),
            None,
            Some(make_fallback(&toasts)),
            crate::load,
        )
        .unwrap();
        assert!(plan.is_some());
        assert_eq!(toasts.lock().unwrap().len(), 3);
        assert!(toasts.lock().unwrap()[2].contains("operation recovered"));
        assert_eq!(
            crate::notifications::current_error(&settings, STUCK_SYNC_LEDGER).unwrap(),
            None
        );

        // 4. A second hang immediately afterward alerts again (not suppressed for 24h).
        assert!(
            recorded_sync_with(
                &config,
                Duration::from_millis(40),
                None,
                Some(make_fallback(&toasts)),
                |_| {
                    assert!(wait_until(Duration::from_secs(5), || {
                        toasts.lock().unwrap().len() == 4
                    }));
                    anyhow::bail!("hung a second time")
                },
            )
            .is_err()
        );
        assert_eq!(toasts.lock().unwrap().len(), 4);
        assert!(toasts.lock().unwrap()[3].contains(STUCK_SYNC_MESSAGE));

        // 5. `clear_tray_stuck_sync` respects `sync.lock` and routes System alerts to fallback
        // without running any stale `alert_command`.
        let mut system_settings = settings.clone();
        system_settings.alert = Some(crate::AlertSettings::System);
        system_settings.alert_command = vec!["ratatoskr-must-not-run".into()];
        let adjusted = tray_stuck_settings(&system_settings, true);
        assert!(adjusted.alert.is_none() && adjusted.alert_command.is_empty());

        crate::notifications::outcome_for_with_fallback(
            &adjusted,
            Some(STUCK_SYNC_MESSAGE),
            STUCK_SYNC_LEDGER,
            Some(&mut |message: &str| {
                toasts.lock().unwrap().push(message.to_owned());
                Ok(())
            }),
        )
        .unwrap();
        let held_lock = crate::config::operation_lock(&system_settings, "sync.lock").unwrap();
        clear_tray_stuck_sync(&system_settings, |message| {
            toasts.lock().unwrap().push(message.to_owned());
            Ok(())
        })
        .unwrap();
        assert!(
            system_settings
                .state_dir
                .join("test")
                .join(STUCK_SYNC_LEDGER)
                .exists(),
            "clear_tray_stuck_sync must not clear while another sync holds sync.lock"
        );
        drop(held_lock);

        let before = toasts.lock().unwrap().len();
        clear_tray_stuck_sync(&system_settings, |message| {
            toasts.lock().unwrap().push(message.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(toasts.lock().unwrap().len(), before + 1);
        assert!(toasts.lock().unwrap().last().unwrap().contains("recovered"));
        assert!(
            !system_settings
                .state_dir
                .join("test")
                .join(STUCK_SYNC_LEDGER)
                .exists()
        );
    }
}
