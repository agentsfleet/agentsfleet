//! Message picture attachments sniff their format from bytes, resize down to
//! 2048 px and auto-compress as JPEG to fit the 5 MiB Base64 wire ceiling, and
//! refuse non-images.

use ::image::codecs::jpeg::JpegEncoder;
use ::image::{ExtendedColorType, ImageEncoder as _, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use guffbolt::MediaType;
use guffbolt::tools::code;
use guffbolt::tools::files::image::message_image;

use super::IMAGE_MAX;
use super::image::{MAX_SIDE, encoded, picture};

fn base64_len(raw: usize) -> usize {
    raw.div_ceil(3) * 4
}

/// A large JPEG photo over the 5 MiB bound is resized to fit 2048 px before
/// weighing, so a real camera photo reaches the model.
#[test]
fn a_photo_over_the_byte_bound_is_resized_before_it_is_weighed() {
    let mut state = 0x9e37_79b9_u32;
    let photo = RgbImage::from_fn(6000, 4000, |x, y| {
        // Mix coarse gradients with deterministic grain so a 6000x4000 JPEG
        // weighs over 8 MiB at high quality while resizing cleanly under 5 MiB.
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [g0, g1, g2, _] = state.to_le_bytes();
        let [rx, ..] = (x / 24).to_le_bytes();
        let [gy, ..] = (y / 16).to_le_bytes();
        let [bxy, ..] = ((x + y) / 40).to_le_bytes();
        Rgb([
            rx.wrapping_add(g0 & 0x3f),
            gy.wrapping_add(g1 & 0x3f),
            bxy.wrapping_add(g2 & 0x3f),
        ])
    });
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 92)
        .write_image(photo.as_raw(), 6000, 4000, ExtendedColorType::Rgb8)
        .expect("encode 6000x4000 JPEG");
    assert!(
        jpeg.len() > IMAGE_MAX,
        "source photo must exceed 5 MiB before resize: {} bytes",
        jpeg.len()
    );

    let attached = message_image(jpeg.into()).expect("resized photo fits under 5 MiB Base64");
    assert_eq!(attached.media_type, MediaType::Jpeg);
    assert!(
        base64_len(attached.data.len()) <= IMAGE_MAX,
        "fitted photo stays under 5 MiB Base64: {} raw ({} base64)",
        attached.data.len(),
        base64_len(attached.data.len())
    );
    let decoded = ::image::load_from_memory_with_format(&attached.data, ImageFormat::Jpeg)
        .expect("fitted JPEG decodes");
    assert_eq!(decoded.width().max(decoded.height()), MAX_SIDE);
}

/// A 2048x2048 PNG over 5 MiB is automatically re-encoded as JPEG so its
/// Base64 payload fits the 5 MiB Messages wire ceiling (`CH09`).
#[test]
fn a_heavy_2048_png_is_auto_compressed_under_the_base64_wire_cap() {
    let mut state = 0x9e37_79b9_u32;
    let pixels = RgbaImage::from_fn(MAX_SIDE, MAX_SIDE, |_x, _y| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        Rgba(state.to_le_bytes())
    });
    let png = encoded(&pixels, MediaType::Png);
    assert!(
        png.len() > IMAGE_MAX,
        "noise PNG exceeds 5 MiB: {}",
        png.len()
    );

    let attached = message_image(png.into()).expect("heavy 2048x2048 PNG auto-compresses");
    assert_eq!(attached.media_type, MediaType::Jpeg);
    assert!(
        base64_len(attached.data.len()) <= IMAGE_MAX,
        "auto-compressed JPEG stays within 5 MiB Base64: {} raw ({} base64)",
        attached.data.len(),
        base64_len(attached.data.len())
    );
    ::image::load_from_memory_with_format(&attached.data, ImageFormat::Jpeg)
        .expect("auto-compressed JPEG decodes");
}

/// A <=2048px PNG between 3.76 MiB and 5.00 MiB raw would exceed 5 MiB after
/// Base64 encoding on the wire (`CH09`); it is auto-compressed as JPEG instead
/// of passing through raw.
#[test]
fn a_raw_png_over_the_base64_threshold_is_auto_compressed() {
    let mut state = 0x9e37_79b9_u32;
    let pixels = RgbaImage::from_fn(1400, 750, |_x, _y| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        Rgba(state.to_le_bytes())
    });
    let png = encoded(&pixels, MediaType::Png);
    assert!(
        png.len() <= IMAGE_MAX && base64_len(png.len()) > IMAGE_MAX,
        "source PNG must fall in the 3.76..=5.00 MiB Base64 danger zone: {} raw ({} base64)",
        png.len(),
        base64_len(png.len())
    );

    let attached = message_image(png.into()).expect("danger-zone PNG auto-compresses");
    assert_eq!(attached.media_type, MediaType::Jpeg);
    assert!(
        base64_len(attached.data.len()) <= IMAGE_MAX,
        "fitted JPEG stays under 5 MiB Base64: {} raw ({} base64)",
        attached.data.len(),
        base64_len(attached.data.len())
    );
}

/// Non-image bytes such as a PDF are refused from magic bytes with
/// `NOT_AN_IMAGE`.
#[test]
fn bytes_that_are_not_a_picture_are_refused() {
    let pdf = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF";
    let refused = message_image(pdf.as_slice().into()).expect_err("PDF is not a picture");
    assert_eq!(refused.error_code, Some(code::NOT_AN_IMAGE));
}

#[test]
fn a_small_picture_passes_through_and_heavy_scaled_gif_auto_compresses() {
    let png = encoded(&picture(3, 2), MediaType::Png);
    let attached = message_image(png.clone().into()).expect("valid PNG passes through");
    assert_eq!(attached.media_type, MediaType::Png);
    assert_eq!(attached.data.as_ref(), png.as_slice());

    let side = MAX_SIDE + 2;
    let mut state = 0x9e37_79b9_u32;
    let pixels = RgbaImage::from_fn(side, side, |_x, _y| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [low, ..] = state.to_le_bytes();
        let index = low & 0x0f;
        Rgba([
            index.wrapping_mul(47),
            index.wrapping_mul(97),
            index.wrapping_mul(137),
            255,
        ])
    });
    let gif = encoded(&pixels, MediaType::Gif);
    assert!(gif.len() <= IMAGE_MAX, "unscaled GIF fits: {}", gif.len());

    let attached = message_image(gif.into()).expect("heavy scaled GIF auto-compresses");
    assert_eq!(attached.media_type, MediaType::Jpeg);
    assert!(
        base64_len(attached.data.len()) <= IMAGE_MAX,
        "auto-compressed GIF fits within 5 MiB Base64: {} base64",
        base64_len(attached.data.len())
    );
}
