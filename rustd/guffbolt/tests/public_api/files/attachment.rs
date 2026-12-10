//! Message attachments must fit both as supplied and after resizing.

use ::image::{Rgba, RgbaImage};
use guffbolt::ImageKind;
use guffbolt::tools::code;
use guffbolt::tools::files::image::message_image;

use super::IMAGE_MAX;
use super::image::{MAX_SIDE, encoded, picture};

#[test]
fn a_message_attachment_checks_its_declared_format_and_size_before_forwarding() {
    let png = encoded(&picture(3, 2), ImageKind::Png);
    let attached = message_image(ImageKind::Png, png.clone().into()).expect("valid attachment");
    assert_eq!(attached.data.as_ref(), png.as_slice());
    let mismatch = message_image(ImageKind::Gif, png.clone().into()).expect_err("mislabeled PNG");
    assert_eq!(
        mismatch.text,
        "[not_an_image] The attached image does not match its declared media type"
    );

    let mut oversized = png;
    oversized.resize(IMAGE_MAX + 1, 0);
    let refused = message_image(ImageKind::Png, oversized.into()).expect_err("too many bytes");
    assert_eq!(refused.error_code, Some(code::FILE_TOO_LARGE));
    assert_eq!(
        refused.text,
        "[file_too_large] An attached image exceeds 5 MiB"
    );
}

#[test]
fn a_compact_gif_is_refused_if_its_resized_png_exceeds_the_attachment_limit() {
    // Sixteen colors keep the input compact. Resizing mixes the colors into
    // many more values, which take more space in the lossless PNG output.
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
    let gif = encoded(&pixels, ImageKind::Gif);
    assert!(
        gif.len() <= IMAGE_MAX,
        "the unscaled GIF fits: {} bytes",
        gif.len()
    );

    let refused =
        message_image(ImageKind::Gif, gif.into()).expect_err("the scaled PNG is too large");

    assert_eq!(refused.error_code, Some(code::FILE_TOO_LARGE));
    assert_eq!(
        refused.text,
        "[file_too_large] An attached image exceeds 5 MiB"
    );
}
