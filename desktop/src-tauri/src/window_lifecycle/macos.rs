//! A macOS window is interactive; background updates never construct a webview.
use super::{background_argument, launch_mode_path, main_window, show};
use anyhow::{Context, Result};
use ratatoskr_core::tray::LaunchMode;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager};

static INSTALLING: AtomicBool = AtomicBool::new(false);

/// ExitRequested must not interrupt the updater between bundle rename and move.
pub(crate) struct InstallGuard;
impl InstallGuard {
    pub(crate) fn acquire() -> Self {
        INSTALLING.store(true, Ordering::Release);
        Self
    }
}
impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::Release);
    }
}
pub(crate) fn installing() -> bool {
    INSTALLING.load(Ordering::Acquire)
}

/// Stage the verified archive with Tauri's installer, then swap the installed
/// bundle without invoking Tauri's administrator-prompt fallback on that path.
pub(crate) struct IdleInstallTarget {
    bundle: PathBuf,
    staging_dir: PathBuf,
}

fn macos_bundle(exe: &Path) -> Option<&Path> {
    let macos = exe.parent()?;
    let bundle = macos.parent()?.parent()?;
    (macos.ends_with("Contents/MacOS") && bundle.extension().is_some_and(|ext| ext == "app"))
        .then_some(bundle)
}

impl IdleInstallTarget {
    pub(crate) fn for_current_app() -> Result<Option<Self>> {
        let exe = std::env::current_exe()?;
        // Outside a bundle, Tauri would target the executable's parent directory.
        let Some(bundle) = macos_bundle(&exe) else {
            return Ok(None);
        };
        let parent = bundle.parent().context("App bundle has no parent")?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        let staging_dir = parent.join(format!(
            ".ratatoskr-update-{}-{}",
            std::process::id(),
            stamp.as_nanos()
        ));
        Ok(Some(Self {
            bundle: bundle.to_owned(),
            staging_dir,
        }))
    }

    fn staged_bundle(&self) -> PathBuf {
        self.staging_dir.join("Ratatoskr.app")
    }

    pub(crate) fn staged_executable(&self) -> PathBuf {
        self.staged_bundle()
            .join("Contents/MacOS/ratatoskr-desktop")
    }

    pub(crate) fn install(
        &self,
        app: &tauri::AppHandle,
        update: &tauri_plugin_updater::Update,
        bytes: Vec<u8>,
    ) -> Result<bool> {
        use std::{fs, os::unix::fs::DirBuilderExt};
        let Some(_installing) = while_idle(app, false, |_| Ok(InstallGuard::acquire()))? else {
            return Ok(false);
        };
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&self.staging_dir)
            .context("Create private staging directory for unattended update")?;
        let result = (|| {
            let staged = self.staged_bundle();
            fs::create_dir(&staged)?;
            update.install(bytes)?;
            let installed = self.bundle.clone();
            // Keep the focus check and the single atomic rename in one native
            // event. The download, extraction, and cleanup run on the worker.
            if while_idle(app, false, move |_| {
                exchange_bundles(&staged, &installed)
                    .context("Replace the app bundle without elevation")
            })?
            .is_none()
            {
                return Ok(false);
            }
            // Record the swap before cleaning the old bundle. Restart intent is
            // written only when the hidden relaunch is about to happen.
            crate::commands::mark_installed_update(&update.version, true);
            Ok(true)
        })();
        if let Err(cleanup) = fs::remove_dir_all(&self.staging_dir) {
            let cleanup = format!("Remove update staging directory: {cleanup}");
            return match result {
                Ok(_) => Err(anyhow::anyhow!(cleanup)),
                Err(error) => Err(anyhow::anyhow!("{error:#}; {cleanup}")),
            };
        }
        result
    }
}

fn exchange_bundles(staged: &Path, installed: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let staged = CString::new(staged.as_os_str().as_bytes())?;
    let installed = CString::new(installed.as_os_str().as_bytes())?;
    // Both paths are NUL-terminated and remain alive for the atomic swap.
    let status =
        unsafe { libc::renamex_np(staged.as_ptr(), installed.as_ptr(), libc::RENAME_SWAP) };
    if status != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
/// Hidden launches and unattended restarts must not take focus.
pub(crate) fn launching_focused() -> bool {
    match launch_mode_path()
        .and_then(|p| ratatoskr_core::tray::peek_restart_mode(&p, background_argument()))
    {
        Ok(mode) => mode == LaunchMode::Focused,
        Err(error) => {
            eprintln!("Ratatoskr restart mode: {error:#}");
            false
        }
    }
}
pub(crate) fn has_window(app: &tauri::AppHandle) -> bool {
    app.get_webview_window("main").is_some()
}
/// Relaunch as the app is now: windowless, in use, or open behind another app.
pub(crate) fn prepare_restart(app: &tauri::AppHandle) -> Result<()> {
    let mode = match app.get_webview_window("main") {
        None => LaunchMode::Hidden,
        Some(window) if window.is_focused()? => LaunchMode::Focused,
        Some(_) => LaunchMode::Unfocused,
    };
    ratatoskr_core::tray::save_restart_mode(&launch_mode_path()?, mode)
}
pub(crate) fn prepare_quiet_restart(_app: &tauri::AppHandle) -> Result<()> {
    ratatoskr_core::tray::save_restart_mode(&launch_mode_path()?, LaunchMode::Hidden)
}
pub(crate) fn cancel_restart(_app: &tauri::AppHandle) -> Result<()> {
    ratatoskr_core::tray::clear_restart_mode(&launch_mode_path()?)
}
pub(crate) fn restart(app: &tauri::AppHandle) -> ! {
    INSTALLING.store(false, Ordering::Release);
    tauri_plugin_single_instance::destroy(app);
    crate::instance::release();
    app.restart()
}

pub(crate) fn single_instance_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_single_instance::init(|app, args, _| {
        if !args.iter().any(|arg| arg == "--background") {
            let handle = app.clone();
            if let Err(error) = app.run_on_main_thread(move || {
                if let Err(error) = open(&handle) {
                    report(&handle, error);
                }
            }) {
                report(app, error.into());
            }
        }
    })
}

/// Restart after an unattended update. The saved launch mode decides whether the window
/// reopens; it overrides the `--background` argument.
fn relaunch(app: &tauri::AppHandle) -> Result<()> {
    let exe = std::env::current_exe()?;
    prepare_restart(app)?;
    tauri_plugin_single_instance::destroy(app);
    crate::instance::release();
    if let Err(error) = ratatoskr_core::updates::start_desktop_hidden(&exe) {
        if let Err(recovery) = crate::instance::claim(false).and_then(|claimed| {
            anyhow::ensure!(claimed, "Another process claimed the desktop instance");
            Ok(app.plugin(single_instance_plugin())?)
        }) {
            anyhow::bail!(
                "Restart after update: {error:#}; restore desktop instance: {recovery:#}"
            );
        }
        return Err(error.context("Restart after update"));
    }
    INSTALLING.store(false, Ordering::Release);
    // The predecessor's plugin Exit event would unlink the successor's socket.
    app.cleanup_before_exit();
    std::process::exit(0);
}

pub(crate) fn quiet_restart(app: &tauri::AppHandle) -> Result<()> {
    // Reopen can arrive while a signed download or bundle replacement is running.
    // Make the final restart decision on the main thread, after queued Reopens.
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(error) = relaunch(&handle) {
            INSTALLING.store(false, Ordering::Release);
            let mut message = format!("Desktop update restart: {error:#}");
            if let Err(error) = cancel_restart(&handle) {
                message.push_str(&format!("; clearing restart intent: {error:#}"));
            }
            if let Err(error) = crate::commands::fail_headless_request(&message) {
                crate::commands::report_headless_error(&format!(
                    "{message}; recording failure: {error:#}"
                ));
            } else {
                crate::commands::report_headless_error(&message);
            }
            handle.exit(1);
        }
    })?;
    Ok(())
}

/// Whether the user is in this app, or left a file picker or dialog open in it. Those are
/// sheets, which take key status from the main window.
fn in_use() -> bool {
    let main_thread = objc2::MainThreadMarker::new().expect("Focus is read on the main thread");
    let app = objc2_app_kit::NSApplication::sharedApplication(main_thread);
    app.isActive()
        || app
            .windows()
            .iter()
            .any(|window| window.attachedSheet().is_some())
}

/// Called from a worker. Make the commit decision after native focus events,
/// including Reopen, and confirm the OS's current focus before proceeding.
pub(crate) fn while_idle<T: Send + 'static>(
    app: &tauri::AppHandle,
    allow_headless: bool,
    action: impl FnOnce(&tauri::AppHandle) -> Result<T> + Send + 'static,
) -> Result<Option<T>> {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let result = (|| {
            let eligible = match handle.get_webview_window("main") {
                Some(_) => crate::update_scheduler::window_idle(&handle) && !in_use(),
                None => allow_headless,
            };
            if eligible {
                return action(&handle).map(Some);
            }
            Ok(None)
        })();
        if send.send(result).is_err() {
            eprintln!("Ratatoskr: idle update worker stopped before the main thread responded");
        }
    })?;
    receive
        .recv()
        .context("Wait for the idle update decision")?
}

pub(crate) fn quiet_restart_if_idle(app: &tauri::AppHandle) -> Result<()> {
    while_idle(app, true, |handle| {
        relaunch(handle).or_else(|error| {
            if let Err(clear) = cancel_restart(handle) {
                anyhow::bail!("{error:#}; clearing restart intent: {clear:#}");
            }
            Err(error)
        })
    })?;
    Ok(())
}

pub(crate) fn open(app: &tauri::AppHandle) -> Result<()> {
    crate::update_scheduler::focus_changed(app, true);
    app.set_activation_policy(tauri::ActivationPolicy::Regular)?;
    show(&main_window(app)?)
}

/// Reopen after an unattended update, leaving focus with the app in use.
fn open_unfocused(app: &tauri::AppHandle) -> Result<()> {
    crate::update_scheduler::focus_changed(app, false);
    app.set_activation_policy(tauri::ActivationPolicy::Regular)?;
    main_window(app)?.show().context("Cannot show main window")
}

pub(crate) fn setup(app: &tauri::AppHandle) -> Result<()> {
    // A corrupt saved intent must be visible in diagnostics, never a hidden dialog.
    let mode = match ratatoskr_core::tray::consume_restart_mode(
        &launch_mode_path()?,
        background_argument(),
    ) {
        Ok(mode) => mode,
        Err(error) => {
            crate::commands::report_headless_error(&format!("Desktop restart intent: {error:#}"));
            LaunchMode::Hidden
        }
    };
    #[cfg(feature = "e2e-webdriver")]
    if mode == LaunchMode::Hidden {
        eprintln!(
            "Ratatoskr headless webviews: {}",
            app.webview_windows().len()
        );
    }
    match mode {
        LaunchMode::Hidden => Ok(app.set_activation_policy(tauri::ActivationPolicy::Accessory)?),
        LaunchMode::Focused => open(app),
        LaunchMode::Unfocused => open_unfocused(app),
    }
}
/// Retire old opt-in login entries; the launchd helper now owns background work.
pub(crate) fn retire_login_entry(app: &tauri::AppHandle) -> Result<()> {
    use tauri_plugin_autostart::ManagerExt;
    retire_login_entry_with(
        || app.autolaunch().is_enabled().map_err(Into::into),
        || app.autolaunch().disable().map_err(Into::into),
    )
}
fn retire_login_entry_with(
    enabled: impl FnOnce() -> Result<bool>,
    disable: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if enabled()? {
        disable()?;
    }
    Ok(())
}
pub(crate) fn report(app: &tauri::AppHandle, error: anyhow::Error) {
    let message = format!("Desktop lifecycle: {error:#}");
    if !has_window(app) {
        crate::commands::report_headless_error(&message);
        return;
    }
    eprintln!("Ratatoskr: {message}");
    if crate::commands::app_error_listener_ready() {
        match app.emit("app-error", Some(&message)) {
            Ok(()) => return,
            Err(error) => eprintln!("Ratatoskr: cannot show lifecycle error: {error:#}"),
        }
    }
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    let mut dialog = app
        .dialog()
        .message(message)
        .title("Ratatoskr Skill Sync")
        .kind(MessageDialogKind::Error);
    if let Some(window) = app.get_webview_window("main") {
        // Without a parent it is not a sheet, and `in_use` could not see it.
        dialog = dialog.parent(&window);
    }
    dialog.show(|_| {});
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_packaged_executable_can_be_an_idle_install_target() {
        assert_eq!(
            macos_bundle(Path::new(
                "/Applications/Ratatoskr.app/Contents/MacOS/ratatoskr-desktop"
            )),
            Some(Path::new("/Applications/Ratatoskr.app"))
        );
        assert_eq!(
            macos_bundle(Path::new("/checkout/target/debug/ratatoskr-desktop")),
            None
        );
        assert_eq!(
            macos_bundle(Path::new("/checkout/Contents/MacOS/ratatoskr-desktop")),
            None
        );
    }

    #[test]
    fn idle_update_swap_keeps_the_previous_bundle_at_the_staging_path() {
        let temp = tempfile::tempdir().unwrap();
        let staged = temp.path().join("staged.app");
        let installed = temp.path().join("installed.app");
        std::fs::create_dir(&staged).unwrap();
        std::fs::create_dir(&installed).unwrap();
        std::fs::write(staged.join("version"), "new").unwrap();
        std::fs::write(installed.join("version"), "old").unwrap();
        if let Err(error) = exchange_bundles(&staged, &installed) {
            // Some filesystems (including HFS+) do not support swap. The idle
            // path must preserve the installed app on them.
            assert!(matches!(
                error.raw_os_error(),
                Some(libc::ENOTSUP | libc::EOPNOTSUPP)
            ));
            assert_eq!(
                std::fs::read_to_string(installed.join("version")).unwrap(),
                "old"
            );
            return;
        }
        assert_eq!(
            std::fs::read_to_string(installed.join("version")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(staged.join("version")).unwrap(),
            "old"
        );
    }
    #[test]
    fn background_has_no_window_and_installation_alone_prevents_exit() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.macos.conf.json")).unwrap();
        assert_eq!(config["app"]["windows"][0]["visible"], false);
        assert_eq!(config["app"]["windows"][0]["create"], false);
        assert!(!installing());
        let guard = InstallGuard::acquire();
        assert!(installing());
        drop(guard);
        assert!(!installing());
    }
    #[test]
    fn login_cleanup_disables_existing_entries_and_surfaces_failures() {
        retire_login_entry_with(|| Ok(false), || panic!("no entry")).unwrap();
        let mut disabled = false;
        retire_login_entry_with(
            || Ok(true),
            || {
                disabled = true;
                Ok(())
            },
        )
        .unwrap();
        assert!(disabled);
        assert!(
            retire_login_entry_with(|| anyhow::bail!("unreadable"), || unreachable!()).is_err()
        );
        assert!(retire_login_entry_with(|| Ok(true), || anyhow::bail!("cannot disable")).is_err());
    }
}
