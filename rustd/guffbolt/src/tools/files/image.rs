//! `image`: a file the model looks at on its next step.
//!
//! The file's bytes stay out of the call's text, which the thread and the
//! trace keep, and ride the output for the loop to attach to this call's
//! result; what the model and the thread read is the path, the kind and the
//! byte count. A wire that cannot be shown an image refuses the call before
//! any read, and a file that is not one of the four kinds the wires take, or
//! does not decode as the one it begins as, is refused after it.
//!
//! A picture longer than the tool's
//! [`Limits::max_image_dimension`](crate::tools::Limits::max_image_dimension)
//! on either side is scaled to
//! fit and written again: the aspect ratio kept, the triangle filter, a PNG,
//! JPEG or WebP in its own kind and a GIF as a PNG, with its RGB color profile
//! and its EXIF data. One that already fits is passed on as the file holds it. A file is read whole
//! or refused, so one longer than one read carries ([`Env::max_read_bytes`]) is
//! not scaled. [`Limits::max_image_bytes`](crate::tools::Limits::max_image_bytes)
//! bounds what the model is shown, so a picture still heavier once scaled is
//! refused.

use bytes::Bytes;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Answer, failed, inside, settled};
use crate::tool::ToolOutput;
use crate::tools::env::Env;
use crate::tools::{Context, Handler, Limits, Schema, code};
use guffbolt_ai::{Media, MediaType};

#[path = "image_codec.rs"]
mod codec;

use codec::{PictureFormat, base64_encoded_len, fitted, sniff_format};

/// What a call reads back when the model's wire takes no image.
const NO_IMAGE_INPUT: &str = "this model's wire takes no image in a tool result";

/// The image media type the wires take that `bytes` begin as, if any.
#[must_use]
pub fn sniffed(bytes: &[u8]) -> Option<MediaType> {
    sniff_format(bytes).map(PictureFormat::media_type)
}

/// `image`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Named {
    /// The image file, relative to the working directory: PNG, JPEG, GIF or
    /// WebP.
    path: String,
}

/// Shows the model a file.
#[derive(Debug, Clone, Copy)]
pub struct ImageTool<'run> {
    env: &'run dyn Env,
    /// Whether the model's wire takes an image with a call's result; the
    /// tool refuses before any read when it does not.
    image_input: bool,
    /// The bounds on what the model is shown.
    bounds: Bounds,
}

/// The longest side a picture is scaled to fit, and the most the scaled
/// picture may weigh.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    max_dimension: u32,
    max_bytes: u64,
}

impl<'run> ImageTool<'run> {
    /// The tool, reading from `env` for a wire that takes an image with a
    /// call's result when `image_input` says so.
    #[must_use]
    pub const fn new(env: &'run dyn Env, image_input: bool) -> Self {
        Self {
            env,
            image_input,
            bounds: Bounds {
                max_dimension: Limits::DEFAULT.max_image_dimension,
                max_bytes: Limits::DEFAULT.max_image_bytes,
            },
        }
    }

    /// The same tool, a picture longer than `max_dimension` pixels on a side
    /// scaled to fit, and one weighing more than `max_bytes` after scaling
    /// refused.
    #[must_use]
    pub const fn with_bounds(mut self, max_dimension: u32, max_bytes: u64) -> Self {
        self.bounds = Bounds {
            max_dimension,
            max_bytes,
        };
        self
    }
}

impl Handler for ImageTool<'_> {
    const NAME: &'static str = "image";
    const DESCRIPTION: &'static str = "Look at an image file in the working directory: PNG, \
        JPEG, GIF or WebP. The image is shown to you with this call's result on your next \
        step.";
    type Arguments = Named;

    fn schema(&self) -> Schema {
        let side = self.bounds.max_dimension;
        let description = format!(
            "{} One longer than {side} pixels on a side is scaled down to fit.",
            Self::DESCRIPTION
        );
        Schema::of::<Named>(Self::DESCRIPTION).with_description(description)
    }

    async fn run(&self, arguments: Named, _context: Context<'_>) -> ToolOutput {
        settled(view(self.env, self.image_input, self.bounds, &arguments.path).await)
    }
}

async fn view(env: &dyn Env, image_input: bool, bounds: Bounds, path: &str) -> Answer {
    if !image_input {
        return Err(no_image_input());
    }
    let path = inside(env, path)?;
    let most = env.max_read_bytes();
    let fetched = env
        .read_file(path, most)
        .await
        .map_err(|failure| failed(&failure))?;
    if fetched.truncated {
        return Err(ToolOutput::failed(
            code::FILE_TOO_LARGE,
            &format!("{path} is longer than {most} bytes"),
        ));
    }
    let kind = sniff_format(&fetched.data).ok_or_else(|| {
        ToolOutput::failed(
            code::NOT_AN_IMAGE,
            &format!("{path} is not a PNG, JPEG, GIF or WebP image"),
        )
    })?;
    let shown = fitted(
        path,
        kind,
        fetched.data,
        bounds.max_dimension,
        bounds.max_bytes,
    )?;
    let bytes = shown.media.data.len();
    let scaled = shown
        .scaled
        .map_or_else(String::new, |scaled| format!(", scaled from {scaled}"));
    let max_bytes = bounds.max_bytes;
    if base64_encoded_len(bytes) > max_bytes {
        return Err(ToolOutput::failed(
            code::FILE_TOO_LARGE,
            &format!("{path} is longer than {max_bytes} bytes{scaled}"),
        ));
    }
    let attached = ToolOutput::succeeded(format!(
        "Attached {path} ({bytes} bytes, {}{scaled}) for your next step",
        shown.media.media_type.media_type()
    ));
    Ok(attached.with_media(shown.media))
}

pub(crate) fn no_image_input() -> ToolOutput {
    ToolOutput::failed(code::IMAGE_INPUT_UNAVAILABLE, NO_IMAGE_INPUT)
}

pub(crate) fn screenshot_image(data: Bytes, limits: Limits) -> Result<Media, ToolOutput> {
    let max_bytes = limits.max_image_bytes;
    let media = fitted(
        "The screenshot",
        PictureFormat::Png,
        data,
        limits.max_image_dimension,
        max_bytes,
    )?
    .media;
    if base64_encoded_len(media.data.len()) > max_bytes {
        return Err(ToolOutput::failed(
            code::FILE_TOO_LARGE,
            &format!("The fitted screenshot exceeds {max_bytes} bytes"),
        ));
    }
    Ok(media)
}

/// Sniff, decode, resize to 2048 px and auto-compress as JPEG if needed, and
/// weigh a message picture attachment's Base64 wire size against the 5 MiB
/// Messages wire ceiling.
///
/// # Errors
/// The bytes do not begin with or decode as a supported picture format, or the
/// fitted picture's Base64 payload still exceeds 5 MiB.
pub fn message_image(data: Bytes) -> Result<Media, ToolOutput> {
    let kind = sniff_format(&data).ok_or_else(|| {
        ToolOutput::failed(
            code::NOT_AN_IMAGE,
            "The attached file is not a PNG, JPEG, GIF or WebP image",
        )
    })?;
    let max_bytes = Limits::DEFAULT.max_image_bytes;
    let media = fitted(
        "The attached image",
        kind,
        data,
        Limits::DEFAULT.max_image_dimension,
        max_bytes,
    )?
    .media;
    if base64_encoded_len(media.data.len()) > max_bytes {
        return Err(ToolOutput::failed(
            code::FILE_TOO_LARGE,
            "An attached image exceeds 5 MiB",
        ));
    }
    Ok(media)
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
