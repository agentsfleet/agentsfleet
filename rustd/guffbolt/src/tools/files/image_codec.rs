//! Picture sniffing, bounded decoding, aspect-preserving resize, metadata-preserving
//! re-encoding, and progressive JPEG auto-compression for tool and message image attachments.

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

use crate::tool::ToolOutput;
use crate::tools::code;
use guffbolt_ai::{Media, MediaType};

/// Maximum decoded pixel allocation accepted by `image` to bound decompression
/// bombs while accommodating a 6000x4000 RGBA photo (~96 MiB plus decoder buffers).
// limit: CH09
const MAX_DECODE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum source pixel dimension decoded before refusing a picture.
// limit: CH09
const MAX_DECODE_DIMENSION: u32 = 16_384;
/// The quality a scaled JPEG is written at.
const JPEG_QUALITY: u8 = 85;
/// Progressive JPEG quality steps tried when re-encoding an oversize picture to
/// fit within the Base64 wire byte cap (`CH09`).
// not a limit: encoding quality ladder to fit pictures inside CH09
const JPEG_QUALITIES: [u8; 4] = [JPEG_QUALITY, 70, 55, 40];
/// Shortest longest-side dimension used when progressively downscaling an
/// oversize picture during JPEG auto-compression (`CH09`).
// not a limit: downscale floor for fitting oversize pictures inside CH09
const MIN_COMPRESS_DIMENSION: u32 = 512;
/// Where an ICC profile names its data's color space.
const ICC_COLOR_SPACE: core::ops::Range<usize> = 16..20;
/// The one color space a profile is kept for: every encoding below writes
/// RGB, and a JPEG decoded from CMYK keeps its source profile, which would
/// mislabel the pixels written.
const ICC_RGB: &[u8] = b"RGB ";

/// Standard padded Base64 byte length of `raw_len` raw bytes.
pub(super) fn base64_encoded_len(raw_len: usize) -> u64 {
    u64::try_from(raw_len)
        .unwrap_or(u64::MAX)
        .div_ceil(3)
        .saturating_mul(4)
}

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
    match image::guess_format(bytes).ok() {
        Some(ImageFormat::Png) => Some(PictureFormat::Png),
        Some(ImageFormat::Jpeg) => Some(PictureFormat::Jpeg),
        Some(ImageFormat::Gif) => Some(PictureFormat::Gif),
        Some(ImageFormat::WebP) => Some(PictureFormat::Webp),
        _ if bytes.starts_with(b"GIF8") => Some(PictureFormat::Gif),
        _ => None,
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
#[derive(Clone)]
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

/// `data`, a `kind` picture at `path`, as the model is shown it: decoded,
/// scaled to fit `max_dimension` when longer, and progressively re-encoded as
/// JPEG when its Base64 wire size still exceeds `max_encoded_bytes`.
///
/// # Errors
/// The picture does not decode as `kind`, or a scaled/re-encoded picture could
/// not be written.
pub(super) fn fitted(
    path: &str,
    kind: PictureFormat,
    data: Bytes,
    max_dimension: u32,
    max_encoded_bytes: u64,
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
    let fits_dimension = from.0 <= max_dimension && from.1 <= max_dimension;
    if fits_dimension && base64_encoded_len(data.len()) <= max_encoded_bytes {
        return Ok(Shown {
            media: Media::new(kind.media_type(), data),
            scaled: None,
        });
    }
    let working = if fits_dimension {
        picture
    } else {
        let resized = picture.resize(max_dimension, max_dimension, FilterType::Triangle);
        let scaled = Scaled {
            from,
            to: (resized.width(), resized.height()),
        };
        let target = written_as(kind);
        let written = rewritten(
            path,
            target,
            scaled,
            encoded(&resized, target, metadata.clone()),
        )?;
        if base64_encoded_len(written.len()) <= max_encoded_bytes {
            return Ok(Shown {
                media: Media::new(target.media_type(), written),
                scaled: Some(scaled),
            });
        }
        resized
    };
    compress_as_jpeg(path, working, from, &metadata, max_encoded_bytes)
}

/// Re-encodes `current` as RGB JPEG, stepping down quality and then dimensions
/// until its Base64 wire length fits `max_encoded_bytes` or the floor is met.
fn compress_as_jpeg(
    path: &str,
    mut current: DynamicImage,
    from: (u32, u32),
    metadata: &Metadata,
    max_encoded_bytes: u64,
) -> Result<Shown, ToolOutput> {
    let mut best: Option<(Bytes, (u32, u32))> = None;
    loop {
        let to = (current.width(), current.height());
        for quality in JPEG_QUALITIES {
            if let Ok(buf) = encode_jpeg(&current, quality, metadata.clone()) {
                if base64_encoded_len(buf.len()) <= max_encoded_bytes {
                    return Ok(finish_jpeg(Bytes::from(buf), from, to));
                }
                if best.as_ref().is_none_or(|(prev, _)| buf.len() < prev.len()) {
                    best = Some((Bytes::from(buf), to));
                }
            }
        }
        let longest = to.0.max(to.1);
        if longest <= MIN_COMPRESS_DIMENSION {
            break;
        }
        let next_side = (longest / 2).max(MIN_COMPRESS_DIMENSION);
        current = current.resize(next_side, next_side, FilterType::Triangle);
    }
    best.map(|(bytes, to)| finish_jpeg(bytes, from, to))
        .ok_or_else(|| {
            let scaled = Scaled {
                from,
                to: (current.width(), current.height()),
            };
            rewrite_failed(path, PictureFormat::Jpeg, scaled)
        })
}

fn finish_jpeg(bytes: Bytes, from: (u32, u32), to: (u32, u32)) -> Shown {
    Shown {
        media: Media::new(MediaType::Jpeg, bytes),
        scaled: (to != from).then_some(Scaled { from, to }),
    }
}

fn rewrite_failed(path: &str, kind: PictureFormat, scaled: Scaled) -> ToolOutput {
    ToolOutput::failed(
        code::NOT_AN_IMAGE,
        &format!(
            "{path} could not be written again as a {} image once scaled from {scaled}",
            named(kind)
        ),
    )
}

/// The bytes `written`, the picture at `path` scaled by `scaled` and written
/// again as `kind`; a write that failed is refused naming both.
pub(super) fn rewritten(
    path: &str,
    kind: PictureFormat,
    scaled: Scaled,
    written: Result<Vec<u8>, ImageError>,
) -> Result<Bytes, ToolOutput> {
    written
        .map(Bytes::from)
        .map_err(|_unwritten| rewrite_failed(path, kind, scaled))
}

fn encode_jpeg(img: &DynamicImage, quality: u8, meta: Metadata) -> Result<Vec<u8>, ImageError> {
    let (mut buf, rgb) = (Vec::new(), img.to_rgb8());
    let mut enc = JpegEncoder::new_with_quality(&mut buf, quality);
    meta.apply(&mut enc)?;
    enc.write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        ExtendedColorType::Rgb8,
    )?;
    Ok(buf)
}

fn write_rgba(
    img: &DynamicImage,
    meta: Metadata,
    mut enc: impl ImageEncoder,
) -> Result<(), ImageError> {
    let rgba = img.to_rgba8();
    meta.apply(&mut enc)?;
    enc.write_image(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        ExtendedColorType::Rgba8,
    )
}

/// `image`, written as `kind`: a JPEG at `JPEG_QUALITY`, a WebP lossless,
/// a PNG as eight-bit RGBA.
pub(super) fn encoded(
    image: &DynamicImage,
    kind: PictureFormat,
    meta: Metadata,
) -> Result<Vec<u8>, ImageError> {
    let mut buf = Vec::new();
    match kind {
        PictureFormat::Jpeg => return encode_jpeg(image, JPEG_QUALITY, meta),
        PictureFormat::Webp => write_rgba(image, meta, WebPEncoder::new_lossless(&mut buf))?,
        PictureFormat::Png | PictureFormat::Gif => {
            write_rgba(image, meta, PngEncoder::new(&mut buf))?;
        }
    }
    Ok(buf)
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
