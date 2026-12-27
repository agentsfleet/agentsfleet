//! Bounded backoff and transient-failure classification for host-side remote
//! git fetches (`FS17`).

use std::time::Duration;

use backon::ExponentialBuilder;

/// Maximum attempts for one remote git fetch (initial attempt plus two retries).
// limit: FS17
const FETCH_MAX_ATTEMPTS: usize = 3;
/// Initial jittered backoff between transient git fetch retries.
// limit: FS17
const FETCH_INITIAL_BACKOFF: Duration = Duration::from_millis(500);
/// Maximum jittered backoff between transient git fetch retries.
// limit: FS17
const FETCH_MAX_BACKOFF: Duration = Duration::from_secs(4);

/// Lowercased prefixes that anchor an HTTP status code inside transport errors
/// (from `gix-transport`, `reqwest`, `curl`, and git HTTP backends) so digits
/// inside repository names such as `service-404.git` never misclassify retries.
const HTTP_STATUS_PREFIXES: [&str; 14] = [
    "status ",
    "status: ",
    "status code ",
    "status code: ",
    "http ",
    "http/1.0 ",
    "http/1.1 ",
    "http/2 ",
    "returned ",
    "returned error: ",
    "code ",
    "code: ",
    "error ",
    "error: ",
];

/// Bounded jittered exponential backoff policy shared by remote mirror fetches.
pub(super) fn retry_builder() -> ExponentialBuilder {
    ExponentialBuilder::default()
        .with_min_delay(FETCH_INITIAL_BACKOFF)
        .with_max_delay(FETCH_MAX_BACKOFF)
        .with_max_times(FETCH_MAX_ATTEMPTS - 1)
        .with_jitter()
}

/// Returns true only when `err` represents a transient remote fetch failure
/// (transport reset, timeout, low-speed abort, HTTP 408/429/5xx). Local
/// `file://` fetches, cancellations, and permanent HTTP 400/401/403/404/422 or
/// auth/refspec errors never retry (`FS17`).
pub(super) fn is_transient_fetch_error(url: &str, err: &(dyn std::error::Error + 'static)) -> bool {
    if url.starts_with("file://") {
        return false;
    }
    let mut combined = String::new();
    let mut transient_io = false;
    for cause in std::iter::successors(Some(err), |cause| cause.source()) {
        if let Some(io_err) = cause.downcast_ref::<std::io::Error>() {
            if io_err.kind() == std::io::ErrorKind::Interrupted {
                return false;
            }
            if matches!(
                io_err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::UnexpectedEof
            ) {
                transient_io = true;
            }
        }
        combined.push_str(&cause.to_string().to_ascii_lowercase());
        combined.push('\n');
    }
    if ["401", "403", "404", "400", "422"]
        .iter()
        .any(|code| contains_http_status(&combined, code))
        || [
            "unauthorized",
            "forbidden",
            "not found",
            "authentication",
            "credentials",
            "invalid url",
            "invalid refspec",
            "interrupted",
            "cancelled",
            "canceled",
            "no such file or directory",
        ]
        .iter()
        .any(|needle| combined.contains(needle))
    {
        return false;
    }
    if transient_io
        || ["408", "429", "500", "502", "503", "504", "529"]
            .iter()
            .any(|code| contains_http_status(&combined, code))
    {
        return true;
    }
    [
        "server error",
        "bad gateway",
        "service unavailable",
        "gateway timeout",
        "too many requests",
        "request timeout",
        "low speed",
        "operation too slow",
        "timed out",
        "timeout",
        "connection reset",
        "connection refused",
        "connection closed",
        "broken pipe",
        "unexpected eof",
        "early eof",
        "could not resolve",
        "temporary failure",
        "curle_",
        "tls",
        "ssl",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

fn contains_http_status(text: &str, code: &str) -> bool {
    let bytes = text.as_bytes();
    for prefix in HTTP_STATUS_PREFIXES {
        let mut start = 0;
        while let Some(rel) = text.get(start..).and_then(|slice| slice.find(prefix)) {
            let prefix_pos = start + rel;
            let code_pos = prefix_pos + prefix.len();
            let prefix_boundary = prefix_pos == 0
                || bytes
                    .get(prefix_pos.saturating_sub(1))
                    .is_none_or(|byte| !byte.is_ascii_alphanumeric());
            if prefix_boundary
                && text
                    .get(code_pos..)
                    .is_some_and(|rest| rest.starts_with(code))
            {
                let after = bytes.get(code_pos + code.len()).copied();
                if after.is_none_or(|byte| !byte.is_ascii_digit()) {
                    return true;
                }
            }
            start = code_pos;
        }
    }
    false
}
