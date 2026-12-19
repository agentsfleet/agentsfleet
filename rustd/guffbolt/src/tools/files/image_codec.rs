//! Picture sniffing, bounded decoding, aspect-preserving resize, and metadata-preserving
//! re-encoding for tool and message image attachments.

use std::io::Cursor;

use bytes::Bytes;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, ImageFormat,
    ImageReader,
};

use super::{JPEG_MAGIC, PNG_MAGIC};
use crate::tool::ToolOutput;
use crate::tools::code;
use guffbolt_ai::{Media, MediaType};

/// How a GIF begins.
const GIF_MAGIC: &[u8] = b"GIF8";
const RIFF_MAGIC: &[u8] = b"RIFF";
/// What a RIFF container says at byte eight when it holds a WebP.
const WEBP_MAGIC: &[u8] = b"WEBP";
/// Where in a RIFF container that word sits.
const WEBP_MAGIC_AT: usize = 8;
/// Maximum decoded pixel allocation accepted by `image` to bound decompression
/// bombs while accommodating a 6000x4000 RGBA photo (~96 MiB plus decoder buffers).
const MAX_DECODE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum source pixel dimension decoded before refusing a picture.
const MAX_DECODE_DIMENSION: u32 = 16_384;
/// The quality a scaled JPEG is written at.
const JPEG_QUALITY: u8 = 85;
/// Where an ICC profile names its data's color space.
const ICC_COLOR_SPACE: core::ops::Range<usize> = 16..20;
/// The one color space a profile is kept for: every encoding below writes
/// RGB, and a JPEG decoded from CMYK keeps its source profile, which would
/// mislabel the pixels written.
const ICC_RGB: &[u8] = b"RGB ";

/// Closed four-format picture tag used internally for decode/encode dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PictureFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl PictureFormat {
    pub(super) const fn media_type(self) -> MediaType {
        match self {
            Self::Png => MediaType::Png,
            Self::Jpeg => MediaType::Jpeg,
            Self::Gif => MediaType::Gif,
            Self::Webp => MediaType::Webp,
        }
    }
}

pub(super) fn sniff_format(bytes: &[u8]) -> Option<PictureFormat> {
    let webp = bytes.starts_with(RIFF_MAGIC)
        && bytes
            .get(WEBP_MAGIC_AT..WEBP_MAGIC_AT + WEBP_MAGIC.len())
            .is_some_and(|word| word == WEBP_MAGIC);
    if bytes.starts_with(PNG_MAGIC) {
        Some(PictureFormat::Png)
    } else if bytes.starts_with(JPEG_MAGIC) {
        Some(PictureFormat::Jpeg)
    } else if bytes.starts_with(GIF_MAGIC) {
        Some(PictureFormat::Gif)
    } else if webp {
        Some(PictureFormat::Webp)
    } else {
        None
    }
}

/// The picture the model is shown, and how it was scaled when it was.
pub(super) struct Shown {
    pub(super) media: Media,
    pub(super) scaled: Option<Scaled>,
}

/// A picture's size before and after it was scaled to fit.
#[derive(Debug, Clone, Copy)]
pub(super) struct Scaled {
    pub(super) from: (u32, u32),
    pub(super) to: (u32, u32),
}

impl core::fmt::Display for Scaled {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self {
            from: (from_width, from_height),
            to: (to_width, to_height),
        } = *self;
        write!(f, "{from_width}x{from_height} to {to_width}x{to_height}")
    }
}

/// What a re-encoded picture carries over from its file: the color profile
/// and the EXIF data, which holds the orientation. Nothing else a format
/// keeps is copied.
pub(super) struct Metadata {
    pub(super) icc_profile: Option<Vec<u8>>,
    pub(super) exif: Option<Vec<u8>>,
}

impl Metadata {
    /// Hands what it carries to `encoder` before the pixels are written.
    fn apply(self, encoder: &mut impl ImageEncoder) -> Result<(), ImageError> {
        if let Some(icc_profile) = self.icc_profile {
            encoder
                .set_icc_profile(icc_profile)
                .map_err(ImageError::Unsupported)?;
        }
        if let Some(exif) = self.exif {
            encoder
                .set_exif_metadata(exif)
                .map_err(ImageError::Unsupported)?;
        }
        Ok(())
    }
}

/// `data`, a `kind` picture at `path`, as the model is shown it: decoded, and
/// scaled to fit `max_dimension` when it is longer.
///
/// # Errors
/// The picture does not decode as `kind`, or the scaled picture could not
/// be written.
pub(super) fn fitted(
    path: &str,
    kind: PictureFormat,
    data: Bytes,
    max_dimension: u32,
) -> Result<Shown, ToolOutput> {
    let undecodable = |_undecodable: ImageError| {
        ToolOutput::failed(
            code::NOT_AN_IMAGE,
            &format!("{path} does not decode as a {} image", named(kind)),
        )
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIMENSION);
    limits.max_image_height = Some(MAX_DECODE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    let mut reader = ImageReader::with_format(Cursor::new(data.as_ref()), format_of(kind));
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(undecodable)?;
    let metadata = Metadata {
        icc_profile: decoder
            .icc_profile()
            .ok()
            .flatten()
            .filter(|profile| profile.get(ICC_COLOR_SPACE) == Some(ICC_RGB)),
        exif: decoder.exif_metadata().ok().flatten(),
    };
    let picture = DynamicImage::from_decoder(decoder).map_err(undecodable)?;
    let from = (picture.width(), picture.height());
    if from.0 <= max_dimension && from.1 <= max_dimension {
        return Ok(Shown {
            media: Media::new(kind.media_type(), data),
            scaled: None,
        });
    }
    let resized = picture.resize(max_dimension, max_dimension, FilterType::Triangle);
    let scaled = Scaled {
        from,
        to: (resized.width(), resized.height()),
    };
    let kind = written_as(kind);
    let data = rewritten(path, kind, scaled, encoded(&resized, kind, metadata))?;
    Ok(Shown {
        media: Media::new(kind.media_type(), data),
        scaled: Some(scaled),
    })
}

/// The bytes `written`, the picture at `path` scaled by `scaled` and written
/// again as `kind`; a write that failed is refused naming both.
pub(super) fn rewritten(
    path: &str,
    kind: PictureFormat,
    scaled: Scaled,
    written: Result<Vec<u8>, ImageError>,
) -> Result<Bytes, ToolOutput> {
    match written {
        Ok(data) => Ok(Bytes::from(data)),
        Err(_unwritten) => Err(ToolOutput::failed(
            code::NOT_AN_IMAGE,
            &format!(
                "{path} could not be written again as a {} image once scaled from {scaled}",
                named(kind)
            ),
        )),
    }
}

/// `image`, written as `kind`: a JPEG at `JPEG_QUALITY`, a WebP lossless,
/// a PNG as eight-bit RGBA.
pub(super) fn encoded(
    image: &DynamicImage,
    kind: PictureFormat,
    metadata: Metadata,
) -> Result<Vec<u8>, ImageError> {
    let mut buffer = Vec::new();
    match kind {
        PictureFormat::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut buffer, JPEG_QUALITY);
            metadata.apply(&mut encoder)?;
            encoder.encode_image(image)?;
        }
        PictureFormat::Webp => {
            let rgba = image.to_rgba8();
            let mut encoder = WebPEncoder::new_lossless(&mut buffer);
            metadata.apply(&mut encoder)?;
            encoder.write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                ExtendedColorType::Rgba8,
            )?;
        }
        PictureFormat::Png | PictureFormat::Gif => {
            let rgba = image.to_rgba8();
            let mut encoder = PngEncoder::new(&mut buffer);
            metadata.apply(&mut encoder)?;
            encoder.write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                ExtendedColorType::Rgba8,
            )?;
        }
    }
    Ok(buffer)
}

/// The kind a scaled `kind` picture is written as: its own, but a GIF, which
/// decodes to its first frame and is written as a PNG.
const fn written_as(kind: PictureFormat) -> PictureFormat {
    match kind {
        PictureFormat::Gif => PictureFormat::Png,
        PictureFormat::Png | PictureFormat::Jpeg | PictureFormat::Webp => kind,
    }
}

/// The decoder `kind` is read with.
const fn format_of(kind: PictureFormat) -> ImageFormat {
    match kind {
        PictureFormat::Png => ImageFormat::Png,
        PictureFormat::Jpeg => ImageFormat::Jpeg,
        PictureFormat::Gif => ImageFormat::Gif,
        PictureFormat::Webp => ImageFormat::WebP,
    }
}

/// What a refusal calls `kind`.
const fn named(kind: PictureFormat) -> &'static str {
    match kind {
        PictureFormat::Png => "PNG",
        PictureFormat::Jpeg => "JPEG",
        PictureFormat::Gif => "GIF",
        PictureFormat::Webp => "WebP",
    }
}
