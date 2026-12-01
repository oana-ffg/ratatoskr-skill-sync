//! Native request polling, the macOS idle installer, and the Windows nightly clock.
#[cfg(target_os = "macos")]
use std::{sync::Mutex, time::Instant};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{Emitter, Manager};

#[derive(Default)]
pub(crate) struct Runtime {
    busy: AtomicBool,
    #[cfg(target_os = "macos")]
    expired: AtomicBool,
    #[cfg(target_os = "macos")]
    idle: Mutex<IdleUpdate>,
    #[cfg(not(target_os = "macos"))]
    startup: tokio::sync::OnceCell<Result<bool, String>>,
}

pub(crate) fn busy(app: &tauri::AppHandle) -> bool {
    app.state::<Runtime>().busy.load(Ordering::Acquire)
}
pub(crate) fn set_busy(app: &tauri::AppHandle, busy: bool) {
    app.state::<Runtime>().busy.store(busy, Ordering::Release);
}

#[cfg(windows)]
pub(crate) fn window_destroyed(app: &tauri::AppHandle) {
    app.state::<Runtime>().window_destroyed();
}
impl Runtime {
    #[cfg(any(windows, all(test, not(target_os = "macos"))))]
    fn window_destroyed(&self) {
        self.busy.store(false, Ordering::Release);
    }
    #[cfg(not(target_os = "macos"))]
    async fn window_startup(
        &self,
        initialize: impl std::future::Future<Output = Result<bool, String>>,
    ) -> Result<bool, String> {
        // Completed startup belongs to the tray session, not each new page. The
        // workspace's durable job status supplies current update diagnostics.
        if self.startup.get().is_some() {
            return Ok(false);
        }
        self.startup.get_or_init(|| initialize).await.clone()
    }
}

pub(crate) async fn window_startup(app: tauri::AppHandle) -> Result<bool, String> {
    #[cfg(not(target_os = "macos"))]
    return app
        .state::<Runtime>()
        .window_startup(crate::commands::automatic_update(app.clone(), true, true))
        .await;
    #[cfg(target_os = "macos")]
    startup(app).await
}

/// Both native startup and the UI await the same decision before enabling work.
#[cfg(not(target_os = "macos"))]
pub(crate) async fn startup(app: tauri::AppHandle) -> Result<bool, String> {
    app.state::<Runtime>()
        .startup
        .get_or_init(|| crate::commands::automatic_update(app.clone(), true, true))
        .await
        .clone()
}

fn report(app: &tauri::AppHandle, result: &Result<bool, String>) {
    let diagnostic = (|| -> anyhow::Result<()> {
        let config = ratatoskr_core::default_config_path()?;
        let error = if config.try_exists()? {
            ratatoskr_core::job_status(&ratatoskr_core::load(&config)?)?
                .desktop_update_error
                .or_else(|| result.as_ref().err().cloned())
        } else {
            result.as_ref().err().cloned()
        };
        #[cfg(windows)]
        let error = error.or(ratatoskr_core::windows_update::failure(
            &ratatoskr_core::updates::desktop_data_dir()?,
        )?);
        if let Some(error) = &error {
            eprintln!("Ratatoskr desktop update: {error}");
        }
        app.emit("app-error", &error)?;
        #[cfg(windows)]
        crate::tray::update_outcome(app, error)?;
        Ok(())
    })();
    if let Err(error) = diagnostic {
        let message = format!("Desktop update diagnostics failed: {error:#}; result: {result:?}");
        eprintln!("Ratatoskr: {message}");
        if let Err(error) = app.emit("app-error", Some(&message)) {
            eprintln!("Ratatoskr: cannot show desktop update error: {error:#}");
        }
        #[cfg(windows)]
        crate::tray::report(app, error);
    }
}

/// CLI requests are polled on their own task, so request work never delays the
/// nightly policy's one-minute clock.
const REQUEST_POLL: Duration = Duration::from_secs(5);

#[cfg(not(target_os = "macos"))]
fn poll_requests(handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = crate::commands::settle_requested_update() {
            report(&handle, &Err(error));
        }
        let mut last_error = None;
        loop {
            tokio::time::sleep(REQUEST_POLL).await;
            // Report a persistent request failure once, not on every poll.
            let failure = crate::commands::requested_update(handle.clone())
                .await
                .err();
            if let Some(error) = &failure
                && failure != last_error
            {
                report(&handle, &Err(error.clone()));
            }
            last_error = failure;
        }
    });
}

pub(crate) fn setup(app: &tauri::App) {
    let handle = app.handle().clone();
    poll_requests(handle.clone());
    #[cfg(target_os = "macos")]
    poll_idle_updates(handle);
    #[cfg(not(target_os = "macos"))]
    tauri::async_runtime::spawn(async move {
        report(&handle, &startup(handle.clone()).await);
        loop {
            // Wall-clock policy is reevaluated after every wake, including after
            // sleep. No dependency on a JS interval or the window being visible.
            tokio::time::sleep(Duration::from_secs(60)).await;
            let checked = crate::commands::automatic_update(handle.clone(), false, false).await;
            report(&handle, &checked);
            if matches!(checked, Ok(true)) && !busy(&handle) {
                let installed =
                    crate::commands::automatic_update(handle.clone(), true, false).await;
                report(&handle, &installed);
            }
        }
    });
}

#[cfg(target_os = "macos")]
const IDLE_BEFORE_UPDATE: Duration = Duration::from_secs(30 * 60);
#[cfg(target_os = "macos")]
const IDLE_UPDATE_RETRY: Duration = Duration::from_secs(60 * 60);

#[cfg(target_os = "macos")]
#[derive(Default)]
struct IdleUpdate {
    // None means focused or focus has yet to be observed.
    unfocused_since: Option<Instant>,
    last_attempt: Option<Instant>,
}

#[cfg(target_os = "macos")]
impl IdleUpdate {
    fn focus_changed(&mut self, focused: bool, now: Instant) {
        if focused {
            self.unfocused_since = None;
        } else {
            self.unfocused_since.get_or_insert(now);
        }
    }

    fn eligible(&self, now: Instant, has_window: bool, busy: bool) -> bool {
        has_window
            && !busy
            && self
                .unfocused_since
                .is_some_and(|since| now.duration_since(since) >= IDLE_BEFORE_UPDATE)
    }

    fn due(&self, now: Instant) -> bool {
        self.last_attempt
            .is_none_or(|last| now.duration_since(last) >= IDLE_UPDATE_RETRY)
    }

    fn begin_attempt(&mut self, now: Instant, has_window: bool, busy: bool) -> bool {
        if !self.eligible(now, has_window, busy) || !self.due(now) {
            return false;
        }
        self.last_attempt = Some(now);
        true
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn focus_changed(app: &tauri::AppHandle, focused: bool) {
    app.state::<Runtime>()
        .idle
        .lock()
        .expect("desktop idle state")
        .focus_changed(focused, Instant::now());
}

#[cfg(target_os = "macos")]
pub(crate) fn window_idle(app: &tauri::AppHandle) -> bool {
    let has_window = crate::window_lifecycle::has_window(app);
    app.state::<Runtime>()
        .idle
        .lock()
        .expect("desktop idle state")
        .eligible(Instant::now(), has_window, busy(app))
}

#[cfg(target_os = "macos")]
pub(crate) fn begin_idle_attempt(app: &tauri::AppHandle) -> bool {
    let has_window = crate::window_lifecycle::has_window(app);
    app.state::<Runtime>()
        .idle
        .lock()
        .expect("desktop idle state")
        .begin_attempt(Instant::now(), has_window, busy(app))
}

#[cfg(target_os = "macos")]
fn idle_attempt_due(app: &tauri::AppHandle) -> bool {
    app.state::<Runtime>()
        .idle
        .lock()
        .expect("desktop idle state")
        .due(Instant::now())
}

#[cfg(target_os = "macos")]
fn record_failed_idle_attempt(app: &tauri::AppHandle) {
    app.state::<Runtime>()
        .idle
        .lock()
        .expect("desktop idle state")
        .last_attempt = Some(Instant::now());
}

#[cfg(target_os = "macos")]
fn poll_idle_updates(handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut restart_failed_at: Option<Instant> = None;
        let mut last_attempt_error = None;
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if window_idle(&handle)
                && crate::commands::installed_update().is_none()
                && idle_attempt_due(&handle)
            {
                let failure = crate::commands::idle_update(handle.clone()).await.err();
                if let Some(error) = &failure {
                    record_failed_idle_attempt(&handle);
                    if failure != last_attempt_error {
                        report(&handle, &Err(error.clone()));
                    }
                }
                last_attempt_error = failure;
            }
            if crate::commands::installed_update().is_some_and(|update| update.restart_when_idle)
                && (window_idle(&handle) || !crate::window_lifecycle::has_window(&handle))
                && restart_failed_at.is_none_or(|last| last.elapsed() >= IDLE_UPDATE_RETRY)
            {
                let app = handle.clone();
                let result = tauri::async_runtime::spawn_blocking(move || {
                    if let Err(error) = crate::commands::restart_idle_update(&app) {
                        let message =
                            format!("Installed the update, but restarting failed: {error:#}");
                        crate::commands::report_headless_error(&message);
                        report(&app, &Err(message));
                        return false;
                    }
                    true
                })
                .await;
                match result {
                    Ok(true) => (),
                    Ok(false) => restart_failed_at = Some(Instant::now()),
                    Err(error) => {
                        restart_failed_at = Some(Instant::now());
                        report(
                            &handle,
                            &Err(format!("Desktop restart task failed: {error}")),
                        );
                    }
                }
            }
        }
    });
}

#[cfg(target_os = "macos")]
pub(crate) async fn startup(_app: tauri::AppHandle) -> Result<bool, String> {
    Ok(false)
}

#[cfg(target_os = "macos")]
pub(crate) fn expired(app: &tauri::AppHandle) -> bool {
    app.state::<Runtime>().expired.load(Ordering::Acquire)
}

#[cfg(target_os = "macos")]
fn pending_request() -> anyhow::Result<bool> {
    Ok(ratatoskr_core::updates::pending_desktop_request(
        &ratatoskr_core::updates::desktop_data_dir()?,
        &std::env::current_exe()?,
    )?
    .is_some())
}

#[cfg(target_os = "macos")]
fn headless_done(window: bool, installing: bool, pending: bool) -> bool {
    !window && !installing && !pending
}

#[cfg(target_os = "macos")]
fn poll_requests(handle: tauri::AppHandle) {
    // The independent deadline also covers a stalled download. Never terminate
    // in the updater's bundle replacement critical section.
    let deadline_handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        if crate::window_lifecycle::has_window(&deadline_handle) {
            return;
        }
        deadline_handle
            .state::<Runtime>()
            .expired
            .store(true, Ordering::Release);
        let message = "Headless desktop update exceeded its 30-minute deadline";
        // Alert at the deadline even if bundle replacement cannot safely stop yet.
        crate::commands::report_headless_error(message);
        while crate::window_lifecycle::installing() {
            tokio::time::sleep(REQUEST_POLL).await;
        }
        if let Err(error) = crate::commands::fail_headless_request(message) {
            crate::commands::report_headless_error(&format!(
                "{message}; recording failure: {error:#}"
            ));
        }
        deadline_handle.exit(1);
    });
    tauri::async_runtime::spawn(async move {
        if let Err(error) = crate::commands::settle_requested_update() {
            crate::commands::report_headless_error(&error);
            if !crate::window_lifecycle::has_window(&handle) {
                handle.exit(1);
                return;
            }
            report(&handle, &Err(error));
        }
        loop {
            // Disk reads/locks stay off the main thread and async executor.
            let pending = tauri::async_runtime::spawn_blocking(pending_request).await;
            match pending {
                Ok(Ok(pending)) => {
                    if headless_done(
                        crate::window_lifecycle::has_window(&handle),
                        crate::window_lifecycle::installing(),
                        pending,
                    ) {
                        handle.exit(0);
                        return;
                    }
                }
                error => {
                    crate::commands::report_headless_error(&format!(
                        "Read desktop update request: {error:?}"
                    ));
                    if !crate::window_lifecycle::has_window(&handle) {
                        handle.exit(1);
                        return;
                    }
                }
            }
            if let Err(error) = crate::commands::requested_update(handle.clone()).await {
                crate::commands::report_headless_error(&error);
            }
            tokio::time::sleep(REQUEST_POLL).await;
        }
    });
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn idle_update_needs_a_clean_open_window_and_continuous_unfocus() {
        let start = Instant::now();
        let threshold = start + IDLE_BEFORE_UPDATE;
        let mut idle = IdleUpdate::default();
        assert!(!idle.eligible(threshold, true, false));
        idle.focus_changed(false, start);
        idle.focus_changed(false, start + Duration::from_secs(1));
        assert!(!idle.eligible(threshold - Duration::from_secs(1), true, false));
        assert!(!idle.eligible(threshold, false, false));
        assert!(!idle.eligible(threshold, true, true));
        assert!(idle.eligible(threshold, true, false));
        idle.focus_changed(true, threshold);
        assert!(!idle.eligible(threshold, true, false));
        idle.focus_changed(false, threshold);
        assert!(!idle.eligible(threshold, true, false));
        assert!(idle.eligible(threshold + IDLE_BEFORE_UPDATE, true, false));
    }

    #[test]
    fn idle_network_attempts_are_at_least_an_hour_apart() {
        let mut idle = IdleUpdate::default();
        let start = Instant::now();
        idle.focus_changed(false, start);
        let first = start + IDLE_BEFORE_UPDATE;
        assert!(!idle.begin_attempt(first, true, true));
        assert!(idle.begin_attempt(first, true, false));
        assert!(!idle.begin_attempt(
            first + IDLE_UPDATE_RETRY - Duration::from_secs(1),
            true,
            false
        ));
        let next = first + IDLE_UPDATE_RETRY;
        idle.focus_changed(true, next);
        assert!(!idle.begin_attempt(next, true, false));
        idle.focus_changed(false, next);
        assert!(idle.begin_attempt(next + IDLE_BEFORE_UPDATE, true, false));
    }

    #[test]
    fn background_exits_without_a_request_but_an_open_window_or_install_keeps_it_alive() {
        assert!(headless_done(false, false, false));
        assert!(!headless_done(false, false, true));
        assert!(!headless_done(false, true, false));
        assert!(!headless_done(true, false, false));
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod window_tests {
    use super::*;
    #[test]
    fn destroying_a_busy_editor_releases_update_deferral() {
        let runtime = Runtime::default();
        runtime.busy.store(true, Ordering::Release);
        runtime.window_destroyed();
        assert!(!runtime.busy.load(Ordering::Acquire));
    }
    #[test]
    fn reopened_windows_do_not_replay_old_startup_failures() {
        tauri::async_runtime::block_on(async {
            let runtime = Runtime::default();
            assert_eq!(
                runtime
                    .window_startup(async { Err("old failure".into()) })
                    .await,
                Err("old failure".into())
            );
            assert_eq!(
                runtime
                    .window_startup(async { panic!("startup must run once") })
                    .await,
                Ok(false)
            );
        });
    }
    #[test]
    fn a_window_opened_during_startup_waits_for_the_same_decision() {
        tauri::async_runtime::block_on(async {
            let runtime = std::sync::Arc::new(Runtime::default());
            let native = runtime.clone();
            let (started, waiting) = tokio::sync::oneshot::channel();
            let (finish, finished) = tokio::sync::oneshot::channel();
            let task = tauri::async_runtime::spawn(async move {
                native
                    .startup
                    .get_or_init(|| async {
                        started.send(()).unwrap();
                        finished.await.unwrap();
                        Err("first failure".into())
                    })
                    .await
                    .clone()
            });
            waiting.await.unwrap();
            let ui = runtime.window_startup(async { panic!("must share native startup") });
            let mut ui = std::pin::pin!(ui);
            // Poll once while the native operation is deliberately unfinished.
            assert!(
                std::future::poll_fn(|cx| std::task::Poll::Ready(ui.as_mut().poll(cx)))
                    .await
                    .is_pending()
            );
            finish.send(()).unwrap();
            assert_eq!(ui.await, Err("first failure".into()));
            assert_eq!(task.await.unwrap(), Err("first failure".into()));
        });
    }
}
