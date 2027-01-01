use crate::{
    SecretReference, Settings,
    config::{atomic_write, no_symlinks},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// The slowest alert commands try a second channel after the first one times out.
const ALERT_COMMAND_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);
const SYSTEM_ALERT_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Default, Deserialize, Serialize)]
struct State {
    #[serde(default)]
    version: u32,
    error: Option<String>,
    sent_at: u64,
    #[serde(default)]
    delivered_error: Option<String>,
    /// Why the pending alert could not be sent. Kept apart from `error`, which later
    /// runs compare, filter and send again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivery_failure: Option<String>,
}

pub(crate) type FallbackAlert<'a> = &'a mut dyn FnMut(&str) -> Result<()>;

pub(crate) fn outcome(settings: &Settings, error: Option<&str>) -> Result<()> {
    outcome_for(settings, error, "notification.json")
}

pub(crate) fn outcome_for(settings: &Settings, error: Option<&str>, filename: &str) -> Result<()> {
    update_for(settings, filename, |_| error.map(str::to_owned))
}

pub(crate) fn outcome_for_with_fallback(
    settings: &Settings,
    error: Option<&str>,
    filename: &str,
    fallback: Option<FallbackAlert<'_>>,
) -> Result<()> {
    update_for_with_fallback(settings, filename, |_| error.map(str::to_owned), fallback)
}

pub(crate) fn has_ledger(settings: &Settings, filename: &str) -> Result<bool> {
    let path = settings.state_dir.join(&settings.machine).join(filename);
    no_symlinks(&path)?;
    Ok(path.try_exists()?)
}

pub(crate) fn has_pending_state(settings: &Settings, filename: &str) -> Result<bool> {
    if !has_ledger(settings, filename)? {
        return Ok(false);
    }
    let file = crate::config::state_lock(settings, &format!("{filename}.lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    let _guard = DeliveryGuard(file);
    let path = settings.state_dir.join(&settings.machine).join(filename);
    no_symlinks(&path)?;
    if !path.try_exists()? {
        return Ok(false);
    }
    let state: State = serde_json::from_slice(&fs::read(path)?)?;
    Ok(state.error.is_some() || state.delivered_error.is_some())
}

/// Deliver recovery if a previous error was delivered on `filename`, then remove the ledger file
/// under its lock so subsequent fast syncs do not acquire locks or read an empty ledger.
pub(crate) fn recover_and_remove_with_fallback(
    settings: &Settings,
    filename: &str,
    fallback: Option<FallbackAlert<'_>>,
) -> Result<()> {
    if !has_ledger(settings, filename)? {
        return Ok(());
    }
    let file = crate::config::state_lock(settings, &format!("{filename}.lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    let _guard = DeliveryGuard(file);
    let path = settings.state_dir.join(&settings.machine).join(filename);
    no_symlinks(&path)?;
    if !path.try_exists()? {
        return Ok(());
    }
    update_locked(settings, &path, |_| None, fallback)?;
    if let Err(error) = fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}

/// Clear and remove a ledger without sending a recovery alert, used when a stuck sync finishes
/// with a concrete error reported on the main sync ledger instead.
pub(crate) fn clear_silently(settings: &Settings, filename: &str) -> Result<()> {
    if !has_ledger(settings, filename)? {
        return Ok(());
    }
    let file = crate::config::state_lock(settings, &format!("{filename}.lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    let _guard = DeliveryGuard(file);
    let path = settings.state_dir.join(&settings.machine).join(filename);
    no_symlinks(&path)?;
    if let Err(error) = fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}

/// Serialize read/decide/deliver across the desktop and helper. Atomic writes
/// alone cannot prevent two processes from delivering the same transition.
pub(crate) fn update_for(
    settings: &Settings,
    filename: &str,
    decide: impl FnOnce(Option<&str>) -> Option<String>,
) -> Result<()> {
    update_for_with_fallback(settings, filename, decide, None)
}

fn update_for_with_fallback(
    settings: &Settings,
    filename: &str,
    decide: impl FnOnce(Option<&str>) -> Option<String>,
    fallback: Option<FallbackAlert<'_>>,
) -> Result<()> {
    let file = crate::config::state_lock(settings, &format!("{filename}.lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    let _guard = DeliveryGuard(file);
    let path = settings.state_dir.join(&settings.machine).join(filename);
    no_symlinks(&path)?;
    update_locked(settings, &path, decide, fallback)
}

fn update_locked(
    settings: &Settings,
    path: &Path,
    decide: impl FnOnce(Option<&str>) -> Option<String>,
    fallback: Option<FallbackAlert<'_>>,
) -> Result<()> {
    let mut stored = if path.try_exists()? {
        Some(fs::read(path)?)
    } else {
        None
    };
    let mut state: State = match &stored {
        Some(bytes) => serde_json::from_slice(bytes)?,
        None => State::default(),
    };
    if state.version == 0 {
        // v0.1 wrote a ledger only after delivery; preserve its 24-hour dedup window.
        if state.sent_at != 0 {
            state.delivered_error = state.error.clone();
        }
        state.version = 1;
    }
    let error = decide(state.error.as_deref());
    let error = error.as_deref();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let undelivered = match error {
        Some(error) => {
            state.sent_at == 0
                || state.delivered_error.as_deref() != Some(error)
                || now.saturating_sub(state.sent_at) >= 86400
        }
        None => state.delivered_error.is_some(),
    };
    let has_route =
        settings.alert.is_some() || !settings.alert_command.is_empty() || fallback.is_some();
    if state.error.as_deref() != error || !undelivered || !has_route {
        state.delivery_failure = None;
    }
    state.error = error.map(str::to_owned);
    // Every sync reaches this. Only a changed outcome may touch the disk.
    store(path, &state, &mut stored)?;
    if !undelivered || !has_route {
        return Ok(());
    }
    let message = error.map_or_else(
        || format!("Ratatoskr {}: operation recovered", settings.machine),
        |e| format!("Ratatoskr {}: {e}", settings.machine),
    );
    if let Some(alert) = &settings.alert {
        if let Err(failure) = alert.deliver(&message) {
            state.delivery_failure = Some(format!("{failure:#}"));
            store(path, &state, &mut stored)?;
            return Err(failure.context("Alert delivery failed"));
        }
    } else if !settings.alert_command.is_empty() {
        let (program, args) = settings
            .alert_command
            .split_first()
            .context("No alert program configured")?;
        let mut command = crate::process::command(program);
        command.args(args).arg(message);
        let output = crate::process::output_within(command, ALERT_COMMAND_LIMIT)
            .context("Run configured alert command")?;
        ensure!(
            output.status.success(),
            "Alert delivery failed with {}",
            output.status
        );
    } else if let Some(deliver) = fallback
        && let Err(failure) = deliver(&message)
    {
        state.delivery_failure = Some(format!("{failure:#}"));
        store(path, &state, &mut stored)?;
        return Err(failure.context("Alert delivery failed"));
    }
    state.delivered_error = error.map(str::to_owned);
    state.delivery_failure = None;
    state.sent_at = now;
    store(path, &state, &mut stored)
}

fn store(path: &Path, state: &State, stored: &mut Option<Vec<u8>>) -> Result<()> {
    let bytes = serde_json::to_vec(state)?;
    if stored.as_ref() != Some(&bytes) {
        atomic_write(path, &bytes)?;
        *stored = Some(bytes);
    }
    Ok(())
}

struct DeliveryGuard(fs::File);
impl Drop for DeliveryGuard {
    fn drop(&mut self) {
        if let Err(error) = fs2::FileExt::unlock(&self.0) {
            eprintln!("Ratatoskr: release notification lock: {error}");
        }
    }
}

/// Retry both undelivered errors and undelivered recovery, preserving dedup.
pub(crate) fn retry_for(settings: &Settings, filename: &str) -> Result<()> {
    update_for(settings, filename, |error| error.map(str::to_owned))
}

pub(crate) fn current_error(settings: &Settings, filename: &str) -> Result<Option<String>> {
    let path = settings.state_dir.join(&settings.machine).join(filename);
    no_symlinks(&path)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    let state: State = serde_json::from_slice(&fs::read(path)?)?;
    Ok(match (state.error, state.delivery_failure) {
        (error, None) => error,
        (error, Some(failure)) => Some(format!(
            "{}; alert delivery failed: {failure}",
            error.as_deref().unwrap_or("Operation recovered")
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn repeating_an_outcome_does_not_rewrite_the_ledger() {
        use std::os::unix::fs::MetadataExt;
        let temp = tempfile::tempdir().unwrap();
        let settings = Settings {
            state_dir: temp.path().canonicalize().unwrap(),
            machine: "test".into(),
            ..Default::default()
        };
        let path = settings.state_dir.join("test/notification.json");
        outcome(&settings, None).unwrap();
        let identity = fs::metadata(&path).unwrap().ino();
        for _ in 0..3 {
            outcome(&settings, None).unwrap();
        }
        assert_eq!(fs::metadata(&path).unwrap().ino(), identity);
        outcome(&settings, Some("failure")).unwrap();
        assert_ne!(fs::metadata(&path).unwrap().ino(), identity);
    }

    #[test]
    fn legacy_ledger_keeps_deduplication_and_failed_delivery_stays_retryable() {
        let temp = tempfile::tempdir().unwrap();
        let settings = Settings {
            state_dir: temp.path().canonicalize().unwrap(),
            machine: "test".into(),
            alert_command: vec!["ratatoskr-test-nonexistent-notifier".into()],
            ..Default::default()
        };
        let path = settings.state_dir.join("test/notification.json");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        atomic_write(
            &path,
            &serde_json::to_vec(
                &serde_json::json!({ "error": "already delivered", "sent_at": now }),
            )
            .unwrap(),
        )
        .unwrap();
        outcome(&settings, Some("already delivered")).unwrap();
        assert!(outcome(&settings, Some("new failure")).is_err());
        assert_eq!(
            current_error(&settings, "notification.json")
                .unwrap()
                .as_deref(),
            Some("new failure")
        );
        assert!(
            outcome(&settings, Some("new failure")).is_err(),
            "Failed delivery must retry immediately rather than dedup the undelivered error"
        );
    }

    #[test]
    fn never_sent_errors_and_recovery_retry_when_a_route_becomes_available() {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let mut settings = Settings {
            source: root.clone(),
            state_dir: root.clone(),
            machine: "test".into(),
            ..Default::default()
        };
        let ledger = root.join("test/notification.json");
        // Even an inconsistent delivered_error cannot suppress a never-sent error.
        atomic_write(
            &ledger,
            &serde_json::to_vec(&serde_json::json!({
                "version": 1, "error": "offline", "delivered_error": "offline", "sent_at": 0
            }))
            .unwrap(),
        )
        .unwrap();
        let recorder = root.join("alerts.gitconfig");
        settings.alert_command = vec![
            "git".into(),
            "config".into(),
            "--file".into(),
            recorder.to_string_lossy().into_owned(),
            "--add".into(),
            "alerts.message".into(),
        ];
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let settings = settings.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    retry_for(&settings, "notification.json").unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let messages = || {
            let output = crate::process::command("git")
                .args(["config", "--file"])
                .arg(&recorder)
                .args(["--get-all", "alerts.message"])
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().lines().count()
        };
        assert_eq!(messages(), 1, "parallel reporters must not double deliver");
        let mut no_route = settings.clone();
        no_route.alert_command.clear();
        outcome(&no_route, None).unwrap();
        assert_eq!(messages(), 1);
        for _ in 0..2 {
            retry_for(&settings, "notification.json").unwrap();
        }
        assert_eq!(messages(), 2, "pending recovery must deliver exactly once");
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AlertSettings {
    System,
    Pushover {
        #[serde(
            alias = "token_env",
            deserialize_with = "crate::secrets::required_reference"
        )]
        token: SecretReference,
        #[serde(
            alias = "user_env",
            deserialize_with = "crate::secrets::required_reference"
        )]
        user: SecretReference,
    },
    Ntfy {
        url: String,
        #[serde(
            default,
            alias = "token_env",
            deserialize_with = "crate::secrets::optional_reference",
            skip_serializing_if = "Option::is_none"
        )]
        token: Option<SecretReference>,
    },
}

fn client_builder() -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .https_only(true)
}

impl AlertSettings {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Pushover { token, user } => {
                token.validate()?;
                user.validate()?;
            }
            Self::Ntfy { url, token } => {
                let parsed = reqwest::Url::parse(url)?;
                ensure!(
                    parsed.scheme() == "https" && parsed.host_str().is_some(),
                    "ntfy requires an HTTPS topic URL"
                );
                ensure!(
                    parsed.username().is_empty() && parsed.password().is_none(),
                    "Store ntfy credentials as a secret reference, not in the URL"
                );
                if let Some(token) = token {
                    token.validate()?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn deliver(&self, message: &str) -> Result<()> {
        self.validate()?;
        let client = client_builder().build()?;
        match self {
            Self::Pushover { token, user } => {
                let token = token
                    .resolve()
                    .context("Resolve Pushover application token")?;
                let user = user.resolve().context("Resolve Pushover user key")?;
                let body: serde_json::Value = client
                    .post("https://api.pushover.net/1/messages.json")
                    .form(&[
                        ("token", token.as_str()),
                        ("user", user.as_str()),
                        ("message", message),
                    ])
                    .send()?
                    .error_for_status()?
                    .json()?;
                ensure!(body["status"] == 1, "Pushover rejected the alert");
            }
            Self::Ntfy { url, token } => {
                let mut request = client.post(url).body(message.to_owned());
                if let Some(token) = token {
                    request =
                        request.bearer_auth(token.resolve().context("Resolve ntfy bearer token")?);
                }
                request.send()?.error_for_status()?;
            }
            Self::System => {
                #[cfg(target_os = "macos")]
                let command = {
                    let mut command = crate::process::command("osascript");
                    command.args([
                        "-e",
                        "on run argv\ndisplay notification (item 1 of argv) with title \"Ratatoskr Skill Sync\"\nend run",
                        message,
                    ]);
                    command
                };
                #[cfg(target_os = "linux")]
                let command = {
                    let mut command = crate::process::command("notify-send");
                    command.args(["Ratatoskr Skill Sync", message]);
                    command
                };
                #[cfg(target_os = "windows")]
                let command = {
                    let mut command = crate::process::command("powershell.exe");
                    command.args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        r#"$ErrorActionPreference='Stop'; [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime] > $null; [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType=WindowsRuntime] > $null; $xml = New-Object Windows.Data.Xml.Dom.XmlDocument; $xml.LoadXml('<toast><visual><binding template="ToastText02"><text id="1">Ratatoskr Skill Sync</text><text id="2"></text></binding></visual></toast>'); $xml.GetElementsByTagName('text').Item(1).InnerText=$env:RATATOSKR_ALERT_MESSAGE; [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Ratatoskr Skill Sync').Show([Windows.UI.Notifications.ToastNotification]::new($xml))"#
                    ]).env("RATATOSKR_ALERT_MESSAGE", message);
                    command
                };
                let result = crate::process::output_within(command, SYSTEM_ALERT_LIMIT)
                    .context("Run system notification")?;
                ensure!(
                    result.status.success(),
                    "System notification failed: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "notifications/transport_tests.rs"]
mod transport_tests;

#[cfg(test)]
mod reference_tests {
    use super::*;
    #[test]
    fn legacy_environment_settings_migrate_without_values() {
        let alert: AlertSettings = serde_json::from_value(serde_json::json!({"kind":"pushover", "token_env":"PUSH_TOKEN", "user_env":"PUSH_USER"})).unwrap();
        alert.validate().unwrap();
        let stored = serde_json::to_value(alert).unwrap();
        assert_eq!(
            stored["token"],
            serde_json::json!({"kind":"environment","variable":"PUSH_TOKEN"})
        );
        assert!(stored.get("token_env").is_none());
        let public: AlertSettings = serde_json::from_value(
            serde_json::json!({"kind":"ntfy","url":"https://ntfy.sh/ratatoskr","token_env":""}),
        )
        .unwrap();
        assert!(serde_json::to_value(public).unwrap().get("token").is_none());
    }
    #[test]
    fn failed_secret_resolution_is_visible_and_retryable() {
        let temp = tempfile::tempdir().unwrap();
        let settings = Settings {
            machine: "test".into(),
            state_dir: temp.path().canonicalize().unwrap(),
            alert: Some(AlertSettings::Pushover {
                token: SecretReference::Environment {
                    variable: "RATATOSKR_MISSING_ALERT_TEST".into(),
                },
                user: SecretReference::Environment {
                    variable: "RATATOSKR_MISSING_USER_TEST".into(),
                },
            }),
            ..Default::default()
        };
        for _ in 0..2 {
            assert!(outcome(&settings, Some("sync failed")).is_err());
            let error = current_error(&settings, "notification.json")
                .unwrap()
                .unwrap();
            assert!(
                error.contains("sync failed")
                    && error.contains("alert delivery failed")
                    && error.contains("variable unavailable")
            );
        }
        let state: State = serde_json::from_slice(
            &fs::read(settings.state_dir.join("test/notification.json")).unwrap(),
        )
        .unwrap();
        assert!(state.delivered_error.is_none());
    }
}
