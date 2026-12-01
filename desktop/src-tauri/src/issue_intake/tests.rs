use super::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

const ID: &str = "d8ff3b0a-e996-4df2-ab3b-58fd8a3c3185";

fn draft() -> ReportDraft {
    ReportDraft {
        report_id: ID.into(),
        summary: None,
        message: " Sync failed.\nPlease see the second line. ".into(),
        reply_to: None,
        include_logs: false,
        logs: None,
    }
}

fn challenge(token: &str, difficulty: u8, seconds: u64) -> Challenge {
    Challenge {
        token: token.into(),
        difficulty,
        deadline: Instant::now() + Duration::from_secs(seconds),
    }
}

#[test]
fn proof_counts_high_bits_and_solves_difficulties_zero_eight_and_twelve() {
    let mut digest = [0; 32];
    digest[1] = 0x10;
    assert!(has_zero_bits(&digest, 0));
    assert!(has_zero_bits(&digest, 8));
    assert!(!has_zero_bits(&digest, 12));
    digest[1] = 0x0f;
    assert!(has_zero_bits(&digest, 12));
    assert!(!has_zero_bits(&digest, 13));
    digest[0] = 1;
    assert!(!has_zero_bits(&digest, 8));

    let cancel = CancellationToken::new();
    for difficulty in [0, 8, 12] {
        let Proof::Nonce(nonce) = solve(challenge("fixture", difficulty, 60), &cancel) else {
            panic!("challenge should yield a nonce");
        };
        let digest = Sha256::digest(format!("fixture:{nonce}"));
        match difficulty {
            0 => assert_eq!(nonce, "0"),
            8 => assert_eq!(digest[0], 0),
            12 => assert_eq!((digest[0], digest[1] & 0xf0), (0, 0)),
            _ => unreachable!(),
        }
    }
}

#[test]
fn proof_stops_when_cancelled_or_expired() {
    let cancel = CancellationToken::new();
    assert!(matches!(
        solve(challenge("fixture", 24, 0), &cancel),
        Proof::Expired
    ));
    cancel.cancel();
    assert!(matches!(
        solve(challenge("fixture", 24, 60), &cancel),
        Proof::Cancelled
    ));
}

#[test]
fn payload_contains_only_the_protocol_fields_and_normalizes_details() {
    let mut report = draft();
    report.summary = Some("   Sync issue   ".into());
    report.reply_to = Some(" person+alias@example.test ".into());
    report.logs = Some(String::new());
    report.validate().unwrap();
    let context = ReportContext::current();
    assert_eq!(
        serde_json::from_slice::<Value>(&body(&report, &context, "token", "0").unwrap()).unwrap(),
        json!({
            "reportId": ID, "project": "ratatoskr-skill-sync", "appVersion": env!("CARGO_PKG_VERSION"),
            "os": context.os, "summary": "Sync issue", "message": "Sync failed.\nPlease see the second line.",
            "replyTo": "person+alias@example.test", "includeLogs": false, "logs": null,
            "challengeToken": "token", "challengeNonce": "0",
        })
    );
    report.logs = Some("unexpected text".into());
    assert_eq!(report.validate().unwrap_err().retry, Retry::EditRequired);
    report.include_logs = true;
    report.validate().unwrap();
    let payload: Value =
        serde_json::from_slice(&body(&report, &context, "token", "0").unwrap()).unwrap();
    assert_eq!(payload["includeLogs"], true);
    assert_eq!(payload["logs"], "unexpected text");
}

#[test]
fn validation_uses_utf16_fields_and_utf8_logs() {
    let mut report = draft();
    report.message = "🦀".repeat(2000);
    report.summary = Some("🦀".repeat(80));
    report.validate().unwrap();
    report.summary = Some("🦀".repeat(81));
    assert!(report.validate().is_err());
    report.summary = Some("embedded\r\nnewline".into());
    assert!(report.validate().is_err());
    report.summary = Some("\r\ntrimmed\r\n".into());
    report.validate().unwrap();
    assert_eq!(report.summary.as_deref(), Some("trimmed"));
    report.message.push('x');
    assert!(report.validate().is_err());
    report.message = "\u{feff} \n".into();
    assert!(report.validate().is_err());
    report.message = "Valid".into();
    for invalid in [
        "Name <a@example.org>",
        "a@example.org,b@example.org",
        "a@localhost",
        "a@exaKple.org",
        "a..b@example.org",
    ] {
        report.reply_to = Some(invalid.into());
        assert!(report.validate().is_err(), "{invalid}");
    }
    report.reply_to = None;
    report.include_logs = true;
    report.logs = Some("🦀".repeat(LOG_BYTES / 4));
    report.validate().unwrap();
    report.logs.as_mut().unwrap().push('x');
    assert!(report.validate().is_err());
}

#[test]
fn body_limit_counts_utf8_and_json_escaping_including_challenge_fields() {
    let mut report = draft();
    report.include_logs = true;
    report.logs = Some("\u{1}".repeat(10_000));
    report.validate().unwrap();
    let context = ReportContext::current();
    let used = body(&report, &context, "token", "0").unwrap().len();
    report
        .logs
        .as_mut()
        .unwrap()
        .push_str(&"x".repeat(BODY_BYTES - used));
    report.validate().unwrap();
    assert_eq!(
        body(&report, &context, "token", "0").unwrap().len(),
        BODY_BYTES
    );
    assert!(body(&report, &context, "token", "10").is_err());
    assert!(body(&report, &context, "tokeé", "0").is_err());
}

struct Request {
    line: String,
    headers: Vec<String>,
    body: String,
}

struct Served {
    status: u16,
    body: Value,
    retry_after: Option<u64>,
    date: Option<&'static str>,
}

fn served(status: u16, body: Value) -> Served {
    Served {
        status,
        body,
        retry_after: None,
        date: None,
    }
}

fn serve_challenge(token: &str, expires_in: i64) -> Served {
    let server_date = "Thu, 01 Jan 2004 00:00:00 GMT";
    let issued_at = DateTime::<Utc>::from(httpdate::parse_http_date(server_date).unwrap());
    Served {
        date: Some(server_date),
        ..served(
            200,
            json!({
                "token": token, "difficulty": 0, "expiresAt": issued_at + chrono::Duration::seconds(expires_in),
            }),
        )
    }
}

fn serve_error(status: u16, error: &str) -> Served {
    served(
        status,
        json!({"ok": false, "error": error, "message": "Never echo raw server text"}),
    )
}

fn exchange(replies: Vec<Served>, report: ReportDraft) -> (Result<Receipt, Failure>, Vec<Request>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut requests = Vec::new();
        for reply in replies {
            let (mut socket, _) = loop {
                match listener.accept() {
                    Ok(socket) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("missing expected HTTP request: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut headers = Vec::new();
            loop {
                let mut header = String::new();
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                headers.push(header.trim_end().to_ascii_lowercase());
            }
            let length = headers
                .iter()
                .find_map(|header| header.strip_prefix("content-length: "))
                .map_or(0, |value| value.parse().unwrap());
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            requests.push(Request {
                line,
                headers,
                body: String::from_utf8(bytes).unwrap(),
            });
            let body = reply.body.to_string();
            let retry = reply
                .retry_after
                .map_or(String::new(), |delay| format!("Retry-After: {delay}\r\n"));
            let date = reply
                .date
                .map_or(String::new(), |date| format!("Date: {date}\r\n"));
            write!(socket, "HTTP/1.1 {} Test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{retry}{date}\r\n{body}", reply.status, body.len()).unwrap();
        }
        requests
    });

    let receipt = tauri::async_runtime::block_on(async {
        Intake {
            client: client_builder().no_proxy().build().unwrap(),
            base: &base,
        }
        .submit(report, &CancellationToken::new(), |_| {})
        .await
    });
    (receipt, server.join().unwrap())
}

#[test]
fn refreshes_expired_proof_and_retries_rejected_challenge_once_with_unchanged_details() {
    let (result, requests) = exchange(
        vec![
            serve_challenge("expired", -1),
            serve_challenge("first", 300),
            serve_error(400, "invalid_challenge"),
            serve_challenge("second", 300),
            served(200, json!({"ok": true, "reportId": ID, "duplicate": true})),
        ],
        draft(),
    );
    assert!(result.unwrap().duplicate);
    let [get_expired, get_first, post_first, get_second, post_second] = requests.as_slice() else {
        panic!("unexpected number of requests");
    };
    for get in [get_expired, get_first, get_second] {
        assert!(get.line.starts_with("GET /v1/challenge "));
    }
    for post in [post_first, post_second] {
        assert!(post.line.starts_with("POST /v1/reports "));
        assert!(
            post.headers
                .contains(&"content-type: application/json".to_owned())
        );
    }
    let mut first: Value = serde_json::from_str(&post_first.body).unwrap();
    let second: Value = serde_json::from_str(&post_second.body).unwrap();
    assert_eq!(first["reportId"], ID);
    assert_eq!(first["challengeNonce"], "0");
    assert_eq!(first["challengeToken"], "first");
    assert_eq!(second["challengeToken"], "second");
    first["challengeToken"] = "second".into();
    assert_eq!(first, second);

    let (result, _) = exchange(
        vec![
            serve_challenge("one", 300),
            serve_error(400, "invalid_challenge"),
            serve_challenge("two", 300),
            serve_error(400, "invalid_challenge"),
        ],
        draft(),
    );
    assert!(
        result
            .unwrap_err()
            .message
            .contains("challenge expired or was rejected")
    );
}

#[test]
fn handles_receipts_and_invalid_challenges_without_false_success() {
    let (result, _) = exchange(
        vec![
            serve_challenge("first", 300),
            served(201, json!({"ok": true, "reportId": ID})),
        ],
        draft(),
    );
    assert!(!result.unwrap().duplicate);
    let (result, _) = exchange(
        vec![
            serve_challenge("first", 300),
            served(201, json!({"ok": true, "reportId": "different"})),
        ],
        draft(),
    );
    assert!(
        result
            .unwrap_err()
            .message
            .contains("could not be confirmed")
    );
    let (result, _) = exchange(
        vec![served(
            200,
            json!({
                "token": "token", "difficulty": 25, "expiresAt": Utc::now() + chrono::Duration::minutes(5),
            }),
        )],
        draft(),
    );
    assert!(result.unwrap_err().message.contains("invalid challenge"));
}

#[test]
fn challenge_expiry_uses_server_date_when_the_local_clock_differs() {
    let (result, _) = exchange(
        vec![
            serve_challenge("issued", 300),
            served(201, json!({"ok": true, "reportId": ID})),
        ],
        draft(),
    );
    assert!(result.unwrap().ok);
}

#[test]
fn missing_server_date_allows_proof_when_the_local_clock_is_ahead() {
    let (result, requests) = exchange(
        vec![
            Served {
                date: None,
                ..serve_challenge("issued", 300)
            },
            served(201, json!({"ok": true, "reportId": ID})),
        ],
        draft(),
    );
    assert!(result.unwrap().ok);
    assert!(requests[1].line.starts_with("POST /v1/reports "));
}

#[test]
fn handles_response_errors_and_honors_delay_without_background_retries() {
    for (status, code, header, retry, delay, text) in [
        (
            400,
            "invalid_report",
            None,
            Retry::EditRequired,
            0,
            "Check the fields",
        ),
        (
            400,
            "invalid_json",
            None,
            Retry::EditRequired,
            0,
            "Check the fields",
        ),
        (
            409,
            "report_pending",
            Some(3),
            Retry::Allowed,
            3,
            "still being delivered",
        ),
        (
            409,
            "report_id_conflict",
            None,
            Retry::EditRequired,
            0,
            "unresolved attempt",
        ),
        (
            413,
            "body_too_large",
            None,
            Retry::EditRequired,
            0,
            "too large",
        ),
        (
            415,
            "unsupported_media_type",
            None,
            Retry::NotAllowed,
            0,
            "report format",
        ),
        (
            429,
            "rate_limited",
            Some(60),
            Retry::Allowed,
            60,
            "too many requests",
        ),
        (
            429,
            "duplicate_report",
            Some(300),
            Retry::NotAllowed,
            300,
            "already received an identical report",
        ),
        (
            502,
            "delivery_failed",
            None,
            Retry::Allowed,
            30,
            "could not deliver",
        ),
        (
            503,
            "service_unavailable",
            None,
            Retry::Allowed,
            0,
            "temporarily unavailable",
        ),
    ] {
        let response = Served {
            retry_after: header,
            ..serve_error(status, code)
        };
        let (result, _) = exchange(vec![serve_challenge("first", 300), response], draft());
        let error = result.unwrap_err();
        assert_eq!(error.retry, retry);
        assert_eq!(error.retry_after_seconds, delay);
        assert_eq!(error.fallback, code != "duplicate_report");
        assert!(error.message.contains(text));
    }
    let (result, _) = exchange(
        vec![Served {
            retry_after: Some(60),
            ..served(
                429,
                json!({"error": "rate_limited", "retryAfterSeconds": 90}),
            )
        }],
        draft(),
    );
    assert_eq!(result.unwrap_err().retry_after_seconds, 90);
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(1000);
    assert_eq!(retry_after("Thu, 01 Jan 1970 00:01:00 GMT", now), Some(59));
}

#[test]
fn validates_before_get_and_reports_network_failure_without_retrying() {
    let (result, requests) = exchange(
        vec![],
        ReportDraft {
            message: String::new(),
            ..draft()
        },
    );
    let error = result.unwrap_err();
    assert_eq!(error.retry, Retry::EditRequired);
    assert!(!error.fallback);
    assert!(requests.is_empty());
    let (result, _) = exchange(vec![serve_challenge("first", 300)], draft());
    let error = result.unwrap_err();
    assert!(error.message.contains("Delivery could not be confirmed"));
    assert!(error.fallback);
}
