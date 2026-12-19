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

/// Proves the stored media type from `bytes`, consulting `declared` only when
/// `infer` does not recognize the bytes and the entire slice is valid UTF-8.
#[must_use]
pub fn detect_media_type(bytes: &[u8], declared: Option<&str>) -> String {
    if let Some(kind) = infer::get(bytes) {
        return kind.mime_type().to_owned();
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
    let base = raw.split(';').next()?.trim().to_ascii_lowercase();
    let subtype = base.strip_prefix("text/")?;
    let valid_subtype = !subtype.is_empty()
        && subtype.len() <= 127
        && subtype
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'+' | b'_'));
    valid_subtype.then_some(base)
}

#[cfg(test)]
#[path = "sniff_tests.rs"]
mod tests;
