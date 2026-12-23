#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod desktop_updates;
mod instance;
mod issue_intake;
#[cfg(windows)]
mod tray;
mod update_scheduler;
#[cfg(any(windows, target_os = "macos"))]
mod window_lifecycle;

#[cfg(all(feature = "e2e-webdriver", not(debug_assertions)))]
compile_error!("e2e-webdriver lets any local process drive the app; use it only in debug builds");

fn main() {
    use tauri::Manager as _;

    match instance::claim(true) {
        Ok(true) => (),
        // Windows forwards a second launch to the tray app through single-instance.
        #[cfg(any(windows, target_os = "macos"))]
        Ok(false) => (),
        #[cfg(not(any(windows, target_os = "macos")))]
        Ok(false) => {
            eprintln!("Ratatoskr: the desktop app is already running");
            return;
        }
        // Keep the app usable; only CLI update requests depend on the instance record.
        Err(error) => eprintln!("Ratatoskr: desktop instance: {error:#}"),
    }
    let builder = tauri::Builder::default();
    // An unattended launch (CLI request, restart after an update) must not take focus.
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(window_lifecycle::launching_focused());
    #[cfg(windows)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|arg| arg == "--background")
                && let Err(error) = window_lifecycle::open(app)
            {
                window_lifecycle::report(app, error);
            }
        }))
        .plugin(tauri_plugin_notification::init());
    #[cfg(target_os = "macos")]
    let builder = builder.plugin(window_lifecycle::single_instance_plugin());
    #[cfg(feature = "e2e-webdriver")]
    let builder = builder.plugin(tauri_plugin_wdio_webdriver::init());
    let autostart = tauri_plugin_autostart::Builder::new();
    #[cfg(any(windows, target_os = "macos"))]
    let autostart = autostart.args(window_lifecycle::AUTOSTART_ARGS);
    builder
        .manage(commands::Reports::default())
        .manage(update_scheduler::Runtime::default())
        .on_page_load(|window, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                commands::set_app_error_listener(false);
                window.state::<commands::Reports>().cancel(None);
            }
        })
        .setup(|app| {
            #[cfg(target_os = "macos")]
            window_lifecycle::setup(app.handle())?;
            #[cfg(windows)]
            tray::setup(app)?;
            #[cfg(target_os = "macos")]
            {
                // Remove the retired login entry; launchd owns background work.
                if let Err(error) = window_lifecycle::retire_login_entry(app.handle()) {
                    window_lifecycle::report(app.handle(), error.context("Open at login"));
                }
            }
            update_scheduler::setup(app);
            Ok(())
        })
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(autostart.build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::report_context,
            commands::report_diagnostics,
            commands::submit_issue_report,
            commands::cancel_issue_report,
            commands::copy_issue_text,
            commands::open_issue_tracker,
            commands::read_job_log,
            commands::preview_stale_target,
            commands::resolve_stale_target,
            commands::preview_legacy_resolution,
            commands::resolve_legacy,
            commands::keep_legacy,
            commands::skill_target_statuses,
            commands::preview_install_path,
            commands::create_desktop_skill,
            commands::different_preview_lines,
            commands::editor_view,
            commands::edit_skill_draft,
            commands::save_skill_draft,
            commands::read_structured_source,
            commands::reconcile_structured_source,
            commands::save_structured_source,
            commands::list_values,
            commands::list_skill_resources,
            commands::add_skill_resource,
            commands::rename_source_skill,
            commands::choose_folder,
            commands::choose_project_source,
            commands::choose_resource,
            commands::read_local_settings,
            commands::reconcile_local_settings,
            commands::save_local_settings,
            commands::read_conflict_source,
            commands::preview_source_edit,
            commands::preview_conflict,
            commands::resolve_conflict,
            commands::preview_agent,
            commands::preview_skill,
            commands::analyze_skill,
            commands::add_agent_target,
            commands::runtime_platform,
            commands::set_app_error_listener,
            commands::login_enabled,
            commands::set_login_enabled,
            commands::read_workspace,
            commands::connect_workspace,
            commands::apply_workspace,
            commands::push_content,
            commands::read_content_status,
            commands::add_monitored_project,
            commands::remove_monitored_project,
            commands::read_global_instructions,
            commands::save_global_instructions,
            commands::analyze_global_instructions,
            commands::preview_global_instructions,
            commands::preview_global_instructions_path,
            commands::read_source_skill,
            commands::set_skill_enabled,
            commands::archive_source_skill,
            commands::restore_workspace,
            commands::sync_workspace,
            commands::set_desktop_busy,
            commands::background_status,
            commands::set_background_preferences,
            commands::migrate_background,
            commands::preview_schedule,
            commands::enable_schedule,
            commands::disable_schedule,
            commands::read_update_settings,
            commands::update_desktop,
            commands::startup_update,
            commands::restart_desktop
        ])
        .build(tauri::generate_context!())
        .expect("Failed to build Ratatoskr Skill Sync")
        .run(|app, event| {
            if matches!(&event, tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } if label == "main")
            {
                app.state::<commands::Reports>().cancel(None);
            }
            #[cfg(target_os = "macos")]
            match event {
                tauri::RunEvent::Reopen { .. } => {
                    if let Err(error) = window_lifecycle::open(app) {
                        window_lifecycle::report(app, error);
                    }
                }
                tauri::RunEvent::ExitRequested { api, .. } if window_lifecycle::installing() => {
                    api.prevent_exit()
                }
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Focused(focused),
                    ..
                } if label == "main" => update_scheduler::focus_changed(app, focused),
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } if label == "main" => app.exit(0),
                _ => (),
            }
            #[cfg(windows)]
            match event {
                tauri::RunEvent::ExitRequested { code, api, .. }
                    if window_lifecycle::prevent_exit(code) =>
                {
                    api.prevent_exit()
                }
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } if label == "main" => {
                    if let Err(error) = window_lifecycle::destroyed(app) {
                        window_lifecycle::report(app, error);
                    }
                }
                _ => (),
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            let _ = (app, event);
        });
}
