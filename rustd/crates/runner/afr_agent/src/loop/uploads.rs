//! Builds user messages for current and earlier turns carrying uploaded files.
//!
//! Current-turn messages include text, one placed or not-placed path line per
//! upload, and `Part::Media` only for kinds the active model lists in
//! `Inputs`. Earlier turns carry path lines alone (no media parts).

use af_guest_wire::uploads::{format_placed_line, format_unplaced_line, sandbox_name};
use af_secrets::Scrub;
use af_wire::run::{RunPayload, RunUpload};
use af_wire::turn::TurnKind;
use guffbolt::tools::files::image::message_image;
use guffbolt::{Inputs, Kind, Media, MediaType, Message, Part};

use crate::engine::{PreparedUpload, UploadPlacement};

/// Builds a history turn's user message: text plus path/not-placed lines only (no media parts).
pub(super) fn history_user_message(
    scrub: &Scrub,
    text: String,
    uploads: &[RunUpload],
    prepared: &[PreparedUpload],
) -> Message {
    let lines = render_lines(scrub, uploads, prepared);
    Message::user(append_lines(text, &lines))
}

/// Builds the current turn's user message with path lines and listed-kind `Part::Media`.
pub(super) fn current_user_message(
    scrub: &Scrub,
    run: &RunPayload<'_>,
    prepared: &[PreparedUpload],
    text: String,
    inputs: Inputs,
) -> Message {
    if run.event.event_type != TurnKind::Chat || run.uploads.is_empty() {
        return Message::user(text);
    }
    let lines = render_lines(scrub, &run.uploads, prepared);
    let combined = append_lines(text, &lines);
    let media: Vec<Media> = run
        .uploads
        .iter()
        .filter_map(|upload| build_media_part(upload, prepared, inputs))
        .collect();
    if media.is_empty() {
        return Message::user(combined);
    }
    let mut parts = Vec::with_capacity(1 + media.len());
    parts.push(Part::text(combined));
    parts.extend(media.into_iter().map(Part::media));
    Message::user_parts(parts)
}

fn build_media_part(
    upload: &RunUpload,
    prepared: &[PreparedUpload],
    inputs: Inputs,
) -> Option<Media> {
    let bytes = find_prepared(prepared, &upload.id).and_then(|item| item.verified_bytes.clone())?;
    let media_type = MediaType::from_media_type(&upload.media_type)?;
    if !inputs.contains(media_type.kind()) {
        return None;
    }
    if media_type.kind() == Kind::Image {
        match message_image(bytes) {
            Ok(img) => Some(attach_name(img, upload.name.as_deref())),
            Err(_refused) => {
                let upload_id = upload.id.as_str();
                tracing::warn!(
                    event = "upload_image_decode_failed",
                    upload_id,
                    reason = "image_prepare_refused",
                    "image upload could not be prepared for model input; falling back to path line"
                ); // log-id-allowed: operator upload fallback event (no filename or bytes)
                None
            }
        }
    } else {
        Some(attach_name(
            Media::new(media_type, bytes),
            upload.name.as_deref(),
        ))
    }
}

fn attach_name(media: Media, raw_name: Option<&str>) -> Media {
    match raw_name.filter(|name| !name.is_empty()) {
        Some(name) => media.with_name(sandbox_name(Some(name))),
        None => media,
    }
}

fn find_prepared<'a>(prepared: &'a [PreparedUpload], id: &str) -> Option<&'a PreparedUpload> {
    prepared.iter().find(|item| item.id == id)
}

fn render_lines(scrub: &Scrub, uploads: &[RunUpload], prepared: &[PreparedUpload]) -> Vec<String> {
    uploads
        .iter()
        .map(|upload| {
            let line = match find_prepared(prepared, &upload.id).map(|item| &item.placement) {
                Some(UploadPlacement::Placed) => format_placed_line(
                    &upload.id,
                    upload.name.as_deref(),
                    &upload.media_type,
                    upload.size_bytes,
                ),
                Some(UploadPlacement::Unplaced { reason }) => {
                    format_unplaced_line(upload.name.as_deref(), reason)
                }
                None => format_unplaced_line(upload.name.as_deref(), "upload unavailable"),
            };
            scrub.text(&line).into_owned()
        })
        .collect()
}

fn append_lines(mut text: String, lines: &[String]) -> String {
    if lines.is_empty() {
        return text;
    }
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&lines.join("\n"));
    text
}
