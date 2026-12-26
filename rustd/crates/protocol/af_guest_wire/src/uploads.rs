//! Shared upload sandbox paths, filename derivation, and model-line formatting.
//!
//! No uploaded filename is refused at ingress. Only the filename placed inside
//! `/workspace/.agentsfleet/uploads/<upload_id>/` is derived so path separators,
//! NUL bytes, `.`, `..`, empty names, or names past the Linux 255-byte segment
//! limit can never escape the upload's folder.

use crate::WORKSPACE_ROOT;

/// Workspace-relative directory where uploaded turn files are placed.
///
/// Guest tree walks and checkpoint scans exclude this directory so uploaded
/// files stay out of quiesce tar streams and checkpoint storage budgets.
pub const UPLOADS_SUBDIR: &str = ".agentsfleet/uploads";

/// Absolute guest directory holding per-upload subdirectories.
pub const UPLOADS_ROOT: &str = "/workspace/.agentsfleet/uploads";

/// Fallback filename used when a sent name is absent, empty, `.`, or `..`.
pub const FALLBACK_SANDBOX_NAME: &str = "file";

/// Maximum size of a single uploaded file (20 MiB).
// limit: FS01
pub const MAX_UPLOAD_BYTES: u64 = 20 * 1024 * 1024;

/// Maximum byte length of a single Linux directory entry (`NAME_MAX`).
// limit: FS02
pub const MAX_SANDBOX_NAME_BYTES: usize = 255;

/// Derives a safe single-segment sandbox filename from any caller-supplied name.
///
/// Replaces `/` and NUL with `_`, maps empty / `.` / `..` to `"file"`, and
/// truncates on a UTF-8 character boundary to at most 255 bytes (the Linux
/// directory entry name limit).
#[must_use]
pub fn sandbox_name(raw: Option<&str>) -> String {
    let replaced: String = raw
        .unwrap_or_default()
        .chars()
        .map(|ch| if ch == '/' || ch == '\0' { '_' } else { ch })
        .collect();
    if replaced.is_empty() || replaced == "." || replaced == ".." {
        return FALLBACK_SANDBOX_NAME.to_owned();
    }
    truncate_utf8(&replaced, MAX_SANDBOX_NAME_BYTES).to_owned()
}

/// Escapes control characters so an untrusted filename or reason cannot inject
/// line breaks or terminal escapes into a model-visible upload line.
#[must_use]
pub fn escape_model_line_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            for escaped in ch.escape_default() {
                out.push(escaped);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Workspace-relative path for one placed upload (`".agentsfleet/uploads/<id>/<name>"`).
#[must_use]
pub fn relative_placed_path(upload_id: &str, raw_name: Option<&str>) -> String {
    format!("{UPLOADS_SUBDIR}/{upload_id}/{}", sandbox_name(raw_name))
}

/// Absolute guest path for one placed upload (`"/workspace/.agentsfleet/uploads/<id>/<name>"`).
#[must_use]
pub fn placed_path(upload_id: &str, raw_name: Option<&str>) -> String {
    format!(
        "{WORKSPACE_ROOT}/{}",
        relative_placed_path(upload_id, raw_name)
    )
}

/// Model-visible summary line for a placed file.
#[must_use]
pub fn format_placed_line(
    upload_id: &str,
    raw_name: Option<&str>,
    media_type: &str,
    size_bytes: u64,
) -> String {
    let display = display_name(raw_name);
    let path = escape_model_line_text(&placed_path(upload_id, raw_name));
    let media = escape_model_line_text(media_type);
    format!("[file {display}, {media}, {size_bytes} bytes: {path}]")
}

/// Model-visible notice line when an upload could not be placed in the sandbox.
#[must_use]
pub fn format_unplaced_line(raw_name: Option<&str>, reason: &str) -> String {
    let display = display_name(raw_name);
    let safe_reason = escape_model_line_text(reason);
    format!("[file {display}: could not be placed: {safe_reason}]")
}

/// Whether a workspace-relative path lies at or beneath `.agentsfleet/uploads`.
#[must_use]
pub fn is_uploads_relative_path(relative: &str) -> bool {
    let mut parts = std::path::Path::new(relative).components().filter(|part| {
        !matches!(
            part,
            std::path::Component::CurDir | std::path::Component::RootDir
        )
    });
    matches!(
        (parts.next(), parts.next()),
        (
            Some(std::path::Component::Normal(first)),
            Some(std::path::Component::Normal(second))
        ) if first == ".agentsfleet" && second == "uploads"
    )
}

fn display_name(raw_name: Option<&str>) -> String {
    let shown = raw_name
        .filter(|name| !name.is_empty())
        .unwrap_or(FALLBACK_SANDBOX_NAME);
    escape_model_line_text(shown)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
