use super::{Reply, off_main_thread, settings};
use crate::issue_intake::{self, Failure, Phase, Receipt, ReportContext, ReportDraft};
use ratatoskr_core::{JobStatus, SyncActivity, job_status, recent_sync_activity};
use std::sync::Mutex;
use tauri::{State, ipc::Channel};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tokio_util::sync::CancellationToken;

const ISSUES_URL: &str = "https://github.com/oana-ffg/ratatoskr-skill-sync/issues";

#[derive(Default)]
pub(crate) struct Reports {
    active: Mutex<Option<(u32, CancellationToken)>>,
    preview: Mutex<Option<String>>,
}

impl Reports {
    fn begin(&self, channel_id: u32) -> Result<Submission<'_>, Failure> {
        let mut active = self.active.lock().expect("report submission lock");
        if active.is_some() {
            return Err(Failure::temporary("Another report is being submitted."));
        }
        let cancel = CancellationToken::new();
        *active = Some((channel_id, cancel.clone()));
        Ok(Submission {
            active: &self.active,
            cancel,
        })
    }

    pub(crate) fn cancel(&self, channel_id: Option<u32>) {
        let active = self.active.lock().expect("report submission lock");
        if let Some((id, token)) = active.as_ref()
            && channel_id.is_none_or(|channel_id| *id == channel_id)
        {
            token.cancel();
        }
    }
}

struct Submission<'a> {
    active: &'a Mutex<Option<(u32, CancellationToken)>>,
    cancel: CancellationToken,
}

impl Drop for Submission<'_> {
    fn drop(&mut self) {
        self.cancel.cancel();
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[tauri::command]
pub(crate) fn report_context() -> ReportContext {
    ReportContext::current()
}

#[tauri::command]
pub(crate) async fn report_diagnostics(state: State<'_, Reports>) -> Reply<String> {
    let preview = off_main_thread(|| {
        Ok(match settings() {
            Ok(settings) => diagnostic_text(
                job_status(&settings).ok().as_ref(),
                recent_sync_activity(&settings).ok().as_ref(),
            ),
            Err(_) => diagnostic_text(None, None),
        })
    })
    .await?;
    *state.preview.lock().expect("report preview lock") = Some(preview.clone());
    Ok(preview)
}

fn diagnostic_text(status: Option<&JobStatus>, recent: Option<&SyncActivity>) -> String {
    use std::fmt::Write as _;

    let context = ReportContext::current();
    let mut text = format!(
        "Ratatoskr {}\nOS/architecture: {}\n",
        context.app_version, context.os
    );
    // Stored details may contain arbitrary user content. Only state presence, fixed
    // categories and bounded counts pass into this diagnostic text.
    if let Some(status) = status {
        let last_sync = match &status.last_run {
            Some(run) if run.error.is_some() => "failed",
            Some(run) if run.finished_at.is_some() => "completed",
            Some(_) => "completion not recorded",
            None => "none recorded",
        };
        let category = status
            .last_run
            .as_ref()
            .and_then(|run| run.problem_identity.as_ref())
            .map(|problem| problem.category());
        let background = if status.background_error.is_some() || status.current_error.is_some() {
            "failure recorded"
        } else {
            "no failure recorded"
        };
        let desktop = if status.desktop_update_error.is_some() {
            "failure recorded"
        } else if status.pending_desktop_update.is_some() {
            "update pending"
        } else {
            "no failure recorded"
        };
        let helper = if status.helper_update_error.is_some() {
            "failure recorded"
        } else {
            "no failure recorded"
        };
        write!(text, "Last recorded sync: {last_sync}").expect("writing to a String is infallible");
        if let Some(category) = category {
            write!(text, " ({category})").expect("writing to a String is infallible");
        }
        write!(text, "\nBackground sync: {background}\nDesktop updater: {desktop}\nHelper updater: {helper}\n")
            .expect("writing to a String is infallible");
    } else {
        text.push_str("Sync and updater status: unavailable\n");
    }
    if let Some(recent) = recent {
        write!(
            text,
            "Recent syncs (up to 10): {} completed, {} failed, {} incomplete",
            recent.completed, recent.failed, recent.incomplete
        )
        .expect("writing to a String is infallible");
    } else {
        text.push_str("Recent sync history: unavailable");
    }
    text
}

#[tauri::command]
pub(crate) async fn submit_issue_report(
    report: ReportDraft,
    state: State<'_, Reports>,
    on_phase: Channel<Phase>,
) -> Result<Receipt, Failure> {
    let submission = state.begin(on_phase.id())?;
    // Only the exact native-generated text can go into the diagnostic field.
    if report.include_logs
        && (report.logs.is_none()
            || *state.preview.lock().expect("report preview lock") != report.logs)
    {
        return Err(Failure::edit(
            "Review the current diagnostic preview or turn off diagnostic logs.",
        ));
    }
    issue_intake::submit(report, &submission.cancel, |phase| {
        if on_phase.send(phase).is_err() {
            eprintln!("Ratatoskr: report progress is no longer available");
            submission.cancel.cancel();
        }
    })
    .await
}

#[tauri::command]
pub(crate) fn cancel_issue_report(channel_id: u32, state: State<'_, Reports>) {
    state.cancel(Some(channel_id));
}

#[tauri::command]
pub(crate) async fn copy_issue_text(app: tauri::AppHandle, text: String) -> Reply<()> {
    off_main_thread(move || {
        app.clipboard()
            .write_text(text)
            .map_err(|_| "Could not write to the clipboard.".into())
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_issue_tracker() -> Reply<()> {
    off_main_thread(|| {
        open::that_detached(ISSUES_URL)
            .map_err(|_| "Could not open public GitHub Issues in your browser.".into())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatoskr_core::JobRun;

    #[test]
    fn diagnostic_text_contains_only_allowlisted_categories_and_counts() {
        let sensitive = "C:\\Users\\private-user\\SKILL.md /Users/private-user/AGENTS.md https://user:token@private-repo.example GITHUB_TOKEN=private-token Authorization: Bearer secret-trace skill body: confidential instruction";
        let status = JobStatus {
            last_run: Some(
                serde_json::from_value::<JobRun>(serde_json::json!({
                    "started_at": 1_234_567,
                    "finished_at": 7_654_321,
                    "error": sensitive,
                    "problem_identity": { "context": sensitive, "kind": { "git": sensitive } },
                }))
                .unwrap(),
            ),
            current_error: Some(sensitive.into()),
            helper_update_error: Some(sensitive.into()),
            desktop_update_error: None,
            pending_desktop_update: Some(sensitive.into()),
            background_error: Some(sensitive.into()),
        };
        let recent = SyncActivity {
            completed: 8,
            failed: 2,
            incomplete: 0,
        };
        let context = ReportContext::current();
        assert_eq!(
            diagnostic_text(Some(&status), Some(&recent)),
            format!(
                "Ratatoskr {}\nOS/architecture: {}\nLast recorded sync: failed (Git)\nBackground sync: failure recorded\nDesktop updater: update pending\nHelper updater: failure recorded\nRecent syncs (up to 10): 8 completed, 2 failed, 0 incomplete",
                context.app_version, context.os
            )
        );
        assert!(diagnostic_text(None, None).contains("Recent sync history: unavailable"));
    }

    #[test]
    fn cancellation_and_permit_cleanup_are_scoped_to_the_active_submission() {
        let state = Reports::default();
        let submission = state.begin(1).unwrap();
        assert!(state.begin(2).is_err());
        state.cancel(Some(2));
        assert!(!submission.cancel.is_cancelled());
        state.cancel(Some(1));
        assert!(submission.cancel.is_cancelled());
        drop(submission);
        let next = state.begin(2).unwrap();
        state.cancel(Some(1));
        assert!(!next.cancel.is_cancelled());
    }
}
