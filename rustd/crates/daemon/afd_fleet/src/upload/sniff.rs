//! Proven media-type detection for uploaded files.
//!
//! Magic-byte detection via `infer` always wins over a caller-declared type.
//! Unrecognized valid UTF-8 preserves a safe declared `text/*` type or defaults
//! to `text/plain`; unrecognized non-UTF-8 bytes become `application/octet-stream`.

use crate::upload::MAX_UPLOAD_BYTES;

/// Fallback type for unrecognized valid UTF-8 bytes.
pub(super) const TEXT_PLAIN: &str = "text/plain";

/// Fallback type for unrecognized non-UTF-8 binary bytes.
pub(super) const OCTET_STREAM: &str = "application/octet-stream";

/// Active content types that must never be stored as executable types (stored XSS defense).
const ACTIVE_MEDIA_TYPES: &[&str] = &[
    "text/html",
    "text/xml",
    "text/javascript",
    "application/xml",
    "application/xhtml+xml",
    "application/javascript",
    "image/svg+xml",
];

/// Proves the stored media type from `bytes`, consulting `declared` only when
/// `infer` does not recognize the bytes and the entire slice is valid UTF-8.
#[must_use]
pub fn detect_media_type(bytes: &[u8], declared: Option<&str>) -> String {
    if let Some(kind) = infer::get(bytes) {
        let mime = kind.mime_type();
        if !ACTIVE_MEDIA_TYPES.contains(&mime) {
            return mime.to_owned();
        }
    }
    if std::str::from_utf8(bytes).is_ok() {
        return declared
            .and_then(normalize_declared_text)
            .unwrap_or_else(|| TEXT_PLAIN.to_owned());
    }
    OCTET_STREAM.to_owned()
}

/// Checks whether a slice length fits within the 20 MiB upload ceiling.
#[must_use]
pub(crate) fn within_upload_ceiling(len: usize) -> bool {
    u64::try_from(len).is_ok_and(|bytes| bytes <= MAX_UPLOAD_BYTES)
}

fn normalize_declared_text(raw: &str) -> Option<String> {
    // Only preserve passive, non-executable text media types so active content
    // (`text/html`, `text/javascript`, `text/xml`, `text/svg+xml`) is always stored as `text/plain`.
    const SAFE_TEXT_TYPES: &[&str] = &[
        "text/plain",
        "text/markdown",
        "text/csv",
        "text/tab-separated-values",
        "text/calendar",
        "text/vcard",
    ];
    let base = raw.split(';').next()?.trim().to_ascii_lowercase();
    SAFE_TEXT_TYPES
        .contains(&base.as_str())
        .then_some(base)
}

#[cfg(test)]
#[path = "sniff_tests.rs"]
mod tests;
