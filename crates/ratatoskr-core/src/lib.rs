/// Operating systems supported by machine profiles and harness definitions.
pub(crate) const SUPPORTED_OS: [&str; 3] = ["linux", "macos", "windows"];

mod desktop_source;
pub use desktop_source::{
    DesktopSourceEdit, SourceEditOutcome, SourceEditResult, SourceEditStage, SourceInstallation,
    SourcePublication, desktop_source_edit, desktop_source_edit_with_progress,
};
mod legacy;
pub use legacy::*;
mod editor;
pub use editor::*;
mod background;
mod config;
mod content;
mod engine;
mod git;
mod jobs;
pub use background::{
    BackgroundNotifications, NotificationKind, SyncWatchdog, clear_tray_stuck_sync,
    record_background_problem, recorded_sync, recorded_sync_with_watchdog, sync_config,
    watch_tray_sync,
};
pub mod tray;
#[cfg(windows)]
pub use schedule::migrate_windows_schedule;
mod notifications;
mod process;
mod project_work;
mod protection;
mod secrets;
pub use notifications::AlertSettings;
pub use secrets::SecretReference;
mod presets;
mod schedule;
mod setup;
mod template;
pub mod updates;
#[cfg(windows)]
pub mod windows_update;

pub use config::{Settings, default_config_path, initialize, load, save};
pub use content::{PreviewFile, PreviewTarget, preview_skill, preview_targets};
pub use content::{
    SkillDocument, SkillEntry, archive_skill, create_skill, disable_skill, list_skills, read_skill,
    write_skill_file,
};
pub use content::{SourceDocument, read_source_file, source_files, write_source_file};
pub use engine::{
    AppliedChanges, Change, Conflict, ConflictAction, HarnessValidation, Plan, PlanChanged,
    ProfileValidation, ResolutionPreview, StaleAction, StaleFile, StaleLocation, StalePreview,
    ValidationContext, ValidationProblem, ValidationReport, ValidationWarning, adopt, apply,
    apply_reviewed, plan, preview_resolution, preview_source_edit, preview_stale_target,
    read_conflict_source, resolve_conflict, resolve_stale_target, restore_backup, stale_targets,
    validate_source,
};
pub use git::{
    ContentStatus, ProjectStatus, add_project, content_status, project_status, push_content,
    push_content_with_progress, remove_project, sync,
};
pub use jobs::{
    JobRun, JobStatus, SyncActivity, detect_helper, job_log, job_status, recent_sync_activity,
};
pub use presets::{
    AgentPreset, AgentTarget, add_agent_target, agent_presets, preview_agent_target,
};
pub use schedule::{Schedule, install_schedule, remove_schedule, schedule_plan};
pub use setup::{clone_content, create_content};

pub use template::{
    TemplateAnalysis, TemplateBlock, TemplateDiagnostic, TemplateVariable, TextRange,
    analyze_global_instructions, analyze_skill,
};

#[cfg(target_os = "macos")]
pub use schedule::schedule_installed;
