use chrono::{DateTime, Utc};
use regex::Regex;
use reqwest::{Client, Response, StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};
use tokio_util::sync::CancellationToken;
use uuid::{Uuid, Variant};

const BASE_URL: &str = "https://issue-intake.firefungames.workers.dev";
const BODY_BYTES: usize = 65_536;
const LOG_BYTES: usize = 50_000;
const RESPONSE_BYTES: usize = 8192;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportContext {
    pub project: &'static str,
    pub app_version: &'static str,
    pub os: String,
}

impl ReportContext {
    pub fn current() -> Self {
        Self {
            project: "ratatoskr-skill-sync",
            app_version: env!("CARGO_PKG_VERSION"),
            os: format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ReportDraft {
    report_id: String,
    summary: Option<String>,
    message: String,
    reply_to: Option<String>,
    pub include_logs: bool,
    pub logs: Option<String>,
}

impl ReportDraft {
    fn validate(&mut self) -> Result<(), Failure> {
        if self.report_id.len() != 36
            || !Uuid::parse_str(&self.report_id)
                .is_ok_and(|id| id.get_version_num() == 4 && id.get_variant() == Variant::RFC4122)
        {
            return Err(Failure::edit("The report ID is invalid."));
        }

        self.summary = optional_line(self.summary.take(), 160, "Summary")?;
        self.reply_to = optional_line(self.reply_to.take(), 254, "Reply email")?;
        if let Some(email) = &self.reply_to
            && !valid_email(email)
        {
            return Err(Failure::edit(
                "Enter a single valid reply email address or leave it blank.",
            ));
        }

        self.message = trim(&self.message).to_owned();
        if self.message.is_empty() || self.message.encode_utf16().count() > 4000 {
            return Err(Failure::edit(
                "Description must be between 1 and 4,000 characters.",
            ));
        }

        match (self.include_logs, self.logs.as_deref()) {
            (false, Some(logs)) if !logs.is_empty() => {
                return Err(Failure::edit(
                    "Turn on diagnostic sharing and review the preview to include diagnostics.",
                ));
            }
            (false, _) => self.logs = None,
            (true, Some(logs)) if logs.len() > LOG_BYTES => return Err(Failure::too_large()),
            (true, _) => (),
        }
        Ok(())
    }
}

fn trim(text: &str) -> &str {
    // Match the intake's JavaScript String.trim(), including a leading BOM.
    text.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

fn optional_line(value: Option<String>, max: usize, name: &str) -> Result<Option<String>, Failure> {
    let Some(value) = value else { return Ok(None) };
    let trimmed = trim(&value);
    if trimmed.contains(['\r', '\n']) || trimmed.encode_utf16().count() > max {
        return Err(Failure::edit(format!(
            "{name} must be one line of at most {max} characters."
        )));
    }
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn valid_email(email: &str) -> bool {
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)^[a-z0-9!#$%&'*+/=?^_`{|}~-]+(?:\.[a-z0-9!#$%&'*+/=?^_`{|}~-]+)*@(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$")
            .expect("static intake email pattern")
    });
    email.find('@').is_some_and(|at| at <= 64) && EMAIL.is_match(email)
}

fn body(
    report: &ReportDraft,
    context: &ReportContext,
    token: &str,
    nonce: &str,
) -> Result<Vec<u8>, Failure> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Payload<'a> {
        #[serde(flatten)]
        report: &'a ReportDraft,
        #[serde(flatten)]
        context: &'a ReportContext,
        challenge_token: &'a str,
        challenge_nonce: &'a str,
    }

    let body = serde_json::to_vec(&Payload {
        report,
        context,
        challenge_token: token,
        challenge_nonce: nonce,
    })
    .map_err(|_| Failure::edit("Could not encode the report as JSON."))?;
    if body.len() > BODY_BYTES {
        return Err(Failure::too_large());
    }
    Ok(body)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChallengeResponse {
    token: String,
    difficulty: u8,
    expires_at: DateTime<Utc>,
}

struct Challenge {
    token: String,
    difficulty: u8,
    deadline: Instant,
}

fn has_zero_bits(digest: &[u8; 32], difficulty: u8) -> bool {
    let bytes = usize::from(difficulty / 8);
    let remaining = difficulty % 8;
    digest[..bytes].iter().all(|byte| *byte == 0)
        && (remaining == 0 || digest[bytes].leading_zeros() >= u32::from(remaining))
}

enum Proof {
    Nonce(String),
    Expired,
    Cancelled,
}

fn solve(challenge: Challenge, cancel: &CancellationToken) -> Proof {
    let mut prefix = Sha256::new();
    prefix.update(challenge.token.as_bytes());
    prefix.update(b":");
    let mut nonce = String::with_capacity(20);
    for counter in 0..=u64::MAX {
        if counter.is_multiple_of(1024) {
            if cancel.is_cancelled() {
                return Proof::Cancelled;
            }
            if Instant::now() >= challenge.deadline {
                return Proof::Expired;
            }
        }
        nonce.clear();
        write!(nonce, "{counter}").expect("writing to a String is infallible");
        let mut digest = prefix.clone();
        digest.update(nonce.as_bytes());
        if has_zero_bits(&digest.finalize().into(), challenge.difficulty) {
            return Proof::Nonce(nonce);
        }
    }
    Proof::Expired
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Preparing,
    Sending,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Retry {
    Allowed,
    EditRequired,
    NotAllowed,
    Cancelled,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Failure {
    message: String,
    retry: Retry,
    retry_after_seconds: u64,
    fallback: bool,
}

impl Failure {
    pub fn temporary(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry: Retry::Allowed,
            retry_after_seconds: 0,
            fallback: false,
        }
    }

    pub fn edit(message: impl Into<String>) -> Self {
        Self {
            retry: Retry::EditRequired,
            ..Self::temporary(message)
        }
    }

    fn cancelled() -> Self {
        Self {
            retry: Retry::Cancelled,
            ..Self::temporary("Report preparation cancelled.")
        }
    }

    fn terminal(message: impl Into<String>) -> Self {
        Self {
            retry: Retry::NotAllowed,
            ..Self::temporary(message)
        }
    }

    fn with_fallback(mut self) -> Self {
        self.fallback = true;
        self
    }

    fn too_large() -> Self {
        Self::edit("The report is too large. Shorten the description or turn off diagnostic logs.")
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Receipt {
    ok: bool,
    report_id: String,
    #[serde(default)]
    duplicate: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorResponse {
    error: Option<String>,
    retry_after_seconds: Option<u64>,
}

fn retry_after(value: &str, now: SystemTime) -> Option<u64> {
    value.parse().ok().or_else(|| {
        let until = httpdate::parse_http_date(value).ok()?;
        let delay = until.duration_since(now).unwrap_or_default();
        Some(delay.as_secs() + u64::from(delay.subsec_nanos() > 0))
    })
}

fn failure(status: StatusCode, response: &ErrorResponse, delay: Option<u64>) -> Failure {
    let code = response.error.as_deref().unwrap_or_default();
    let mut failure = match (status.as_u16(), code) {
        (400, "invalid_challenge") => {
            Failure::temporary("The reporting challenge expired or was rejected. Try again.")
        }
        (400, _) => Failure::edit(
            "The service rejected the report details. Check the fields and try again.",
        ),
        (409, "report_pending") => Failure::temporary(
            "This report is still being delivered. Retry the same report when the wait ends.",
        ),
        (409, "report_id_conflict") => Failure::edit(
            "This report ID has an unresolved attempt with different details. Restore the original details to retry it, or edit the report to send a separate one.",
        ),
        (413, _) => Failure::too_large(),
        (415, _) => Failure::terminal(
            "The service did not accept the report format. You can copy the report and open public GitHub Issues.",
        ),
        (429, "duplicate_report") => Failure::terminal(
            "The service already received an identical report. There is no need to resubmit it.",
        ),
        (429, _) => Failure::temporary(
            "The reporting service received too many requests. Try again when the wait ends.",
        ),
        (502, _) => Failure::temporary(
            "The service could not deliver your report. Try again when the wait ends.",
        ),
        (503, _) => {
            Failure::temporary("Issue reporting is temporarily unavailable. Try again later.")
        }
        _ => Failure::temporary(
            "The reporting service returned an unexpected response. Try again later.",
        ),
    };
    failure.fallback = (status.as_u16(), code) != (429, "duplicate_report");
    failure.retry_after_seconds = delay
        .into_iter()
        .chain(response.retry_after_seconds)
        .max()
        .unwrap_or_default()
        .max(if status.as_u16() == 502 { 30 } else { 0 });
    failure
}

struct Intake<'a> {
    client: Client,
    base: &'a str,
}

fn client_builder() -> reqwest::ClientBuilder {
    // Match the updater's TLS provider. A concurrent initialization can only
    // mean a provider is already available for reqwest to use.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
}

impl Intake<'_> {
    async fn challenge(&self) -> Result<Challenge, Failure> {
        let started = Instant::now();
        let response = self
            .client
            .get(format!("{}/v1/challenge", self.base))
            .send()
            .await
            .map_err(|_| {
                Failure::temporary(
                    "Could not reach the reporting service. Check your connection and try again.",
                )
                .with_fallback()
            })?;
        let response = read_response(
            response,
            "Could not read the reporting challenge. Try again.",
        )
        .await?;
        if response.status != StatusCode::OK {
            return Err(response.failure());
        }

        let challenge: ChallengeResponse =
            serde_json::from_slice(&response.body).map_err(|_| {
                Failure::temporary(
                    "The reporting service returned an invalid challenge. Try again.",
                )
                .with_fallback()
            })?;
        if trim(&challenge.token).is_empty() || challenge.difficulty > 24 {
            return Err(Failure::temporary(
                "The reporting service returned an invalid challenge. Try again.",
            )
            .with_fallback());
        }
        // Use server time when available so skew on this computer cannot
        // discard a valid challenge. Start counting from before the GET.
        let lifetime = response.date.map_or(Duration::from_secs(270), |date| {
            (challenge.expires_at - DateTime::<Utc>::from(date))
                .to_std()
                .unwrap_or_default()
                .min(Duration::from_secs(300))
        });
        Ok(Challenge {
            token: challenge.token,
            difficulty: challenge.difficulty,
            deadline: started + lifetime,
        })
    }

    async fn submit(
        &self,
        mut report: ReportDraft,
        cancel: &CancellationToken,
        progress: impl Fn(Phase),
    ) -> Result<Receipt, Failure> {
        report.validate()?;
        let context = ReportContext::current();
        // Reject bodies that can't possibly fit before using a challenge.
        body(&report, &context, "", "")?;
        let mut refreshed_expired = false;
        let mut refreshed_rejected = false;
        loop {
            progress(Phase::Preparing);
            if cancel.is_cancelled() {
                return Err(Failure::cancelled());
            }
            let challenge = cancel
                .run_until_cancelled(self.challenge())
                .await
                .ok_or_else(Failure::cancelled)??;
            let token = challenge.token.clone();
            let deadline = challenge.deadline;
            let proof = tauri::async_runtime::spawn_blocking({
                let cancel = cancel.clone();
                move || solve(challenge, &cancel)
            })
            .await
            .map_err(|_| {
                Failure::temporary("Could not prepare the reporting challenge. Try again.")
            })?;

            if cancel.is_cancelled() {
                return Err(Failure::cancelled());
            }
            let payload = match proof {
                Proof::Cancelled => return Err(Failure::cancelled()),
                Proof::Nonce(nonce) => Some(body(&report, &context, &token, &nonce)?),
                Proof::Expired => None,
            };
            let Some(payload) = payload.filter(|_| Instant::now() < deadline) else {
                if refreshed_expired {
                    return Err(
                        Failure::temporary("The reporting challenge expired. Try again.")
                            .with_fallback(),
                    );
                }
                refreshed_expired = true;
                continue;
            };
            if cancel.is_cancelled() {
                return Err(Failure::cancelled());
            }
            // Once the POST starts, wait for a receipt or an ambiguous delivery error.
            progress(Phase::Sending);
            let response = self
                .client
                .post(format!("{}/v1/reports", self.base))
                .header(header::CONTENT_TYPE, "application/json")
                .body(payload)
                .send()
                .await
                .map_err(|_| unknown_delivery())?;
            let response = read_response(response, "Could not read the report receipt. Delivery is unconfirmed. Retry the same report.").await?;
            match response.status {
                StatusCode::CREATED | StatusCode::OK => {
                    let receipt: Receipt =
                        serde_json::from_slice(&response.body).map_err(|_| unknown_delivery())?;
                    if !receipt.ok
                        || receipt.report_id != report.report_id
                        || receipt.duplicate != (response.status == StatusCode::OK)
                    {
                        return Err(unknown_delivery());
                    }
                    return Ok(receipt);
                }
                _ => {
                    let error = response.error();
                    if response.status == StatusCode::BAD_REQUEST
                        && error.error.as_deref() == Some("invalid_challenge")
                        && !refreshed_rejected
                        && response.retry_after.unwrap_or_default() == 0
                        && error.retry_after_seconds.unwrap_or_default() == 0
                    {
                        refreshed_rejected = true;
                        continue;
                    }
                    return Err(failure(response.status, &error, response.retry_after));
                }
            }
        }
    }
}

fn unknown_delivery() -> Failure {
    Failure::temporary(
        "Delivery could not be confirmed. Check your connection and retry the same report.",
    )
    .with_fallback()
}

struct IntakeResponse {
    status: StatusCode,
    date: Option<SystemTime>,
    retry_after: Option<u64>,
    body: Vec<u8>,
}

impl IntakeResponse {
    fn error(&self) -> ErrorResponse {
        // Proxies can return their own non-JSON errors. The status and header still apply.
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    fn failure(&self) -> Failure {
        failure(self.status, &self.error(), self.retry_after)
    }
}

async fn read_response(
    mut response: Response,
    read_error: &str,
) -> Result<IntakeResponse, Failure> {
    let status = response.status();
    let date = response
        .headers()
        .get(header::DATE)
        .and_then(|value| httpdate::parse_http_date(value.to_str().ok()?).ok());
    let retry_after = response
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| retry_after(value, date.unwrap_or_else(SystemTime::now)));
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= RESPONSE_BYTES - body.len() => {
                body.extend_from_slice(&chunk)
            }
            Ok(None) => break,
            Ok(Some(_)) | Err(_) if !status.is_success() => {
                body.clear();
                break;
            }
            Ok(Some(_)) | Err(_) => return Err(Failure::temporary(read_error).with_fallback()),
        }
    }
    Ok(IntakeResponse {
        status,
        date,
        retry_after,
        body,
    })
}

pub(crate) async fn submit(
    report: ReportDraft,
    cancel: &CancellationToken,
    progress: impl Fn(Phase),
) -> Result<Receipt, Failure> {
    let client = client_builder()
        .https_only(true)
        .build()
        .map_err(|_| Failure::temporary("Could not start the reporting connection. Try again."))?;
    Intake {
        client,
        base: BASE_URL,
    }
    .submit(report, cancel, progress)
    .await
}

#[cfg(test)]
mod tests;
