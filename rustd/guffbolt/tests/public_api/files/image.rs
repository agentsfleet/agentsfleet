//! `image` attaches a picture the wire takes, scales one longer than
//! 2,048 px on a side down to fit, and refuses the rest.

use ::image::codecs::gif::GifEncoder;
use ::image::codecs::jpeg::JpegEncoder;
use ::image::codecs::png::PngEncoder;
use ::image::codecs::webp::WebPEncoder;
use ::image::{ExtendedColorType, ImageEncoder, ImageFormat, Rgba, RgbaImage};

use super::*;

/// The longest side the model is shown: 2,048 px.
pub(super) const MAX_SIDE: u32 = 2048;

/// A `width` by `height` picture in two colours, so a scaled one is not one
/// flat colour.
pub(super) fn picture(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, _y| {
        if x % 2 == 0 {
            Rgba([200, 40, 40, 255])
        } else {
            Rgba([40, 40, 200, 255])
        }
    })
}

/// A `width` by `height` picture no compressor shrinks: each pixel's four
/// channels from a xorshift, so its PNG weighs about its raw size.
fn noise(width: u32, height: u32) -> RgbaImage {
    let pixel_count = usize::try_from(width)
        .expect("width fits usize")
        .checked_mul(usize::try_from(height).expect("height fits usize"))
        .expect("pixel count fits usize");
    let mut raw = vec![0u8; pixel_count.checked_mul(4).expect("byte count fits usize")];
    let mut state = 0x9e37_79b9_u32;
    for px in raw.as_chunks_mut::<4>().0 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *px = state.to_le_bytes();
    }
    RgbaImage::from_raw(width, height, raw).expect("noise RGBA buffer matches dimensions")
}

/// `pixels` written as `kind`, the way a file on disk holds it.
pub(super) fn encoded(pixels: &RgbaImage, kind: MediaType) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (width, height) = pixels.dimensions();
    match kind {
        MediaType::Png => PngEncoder::new(&mut bytes)
            .write_image(pixels.as_raw(), width, height, ExtendedColorType::Rgba8)
            .expect("a PNG"),
        MediaType::Jpeg => {
            let rgb = ::image::DynamicImage::ImageRgba8(pixels.clone()).to_rgb8();
            JpegEncoder::new_with_quality(&mut bytes, 90)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .expect("a JPEG");
        }
        MediaType::Gif => GifEncoder::new(&mut bytes)
            .encode(pixels.as_raw(), width, height, ExtendedColorType::Rgba8)
            .expect("a GIF"),
        MediaType::Webp => WebPEncoder::new_lossless(&mut bytes)
            .write_image(pixels.as_raw(), width, height, ExtendedColorType::Rgba8)
            .expect("a WebP"),
        other => unreachable!("non-image media type in picture fixture: {other:?}"),
    }
    bytes
}

/// The width and height `bytes`, a `format` picture, decode to.
fn dimensions(bytes: &[u8], format: ImageFormat) -> (u32, u32) {
    let decoded = ::image::load_from_memory_with_format(bytes, format).expect("it decodes");
    (decoded.width(), decoded.height())
}

fn single_media<'a>(output: &'a ToolOutput, label: &str) -> &'a guffbolt::Media {
    assert_eq!(output.media.len(), 1, "{label}");
    output.media.first().expect("an image rides the output")
}

#[tokio::test]
async fn image_attaches_each_kind_the_wires_take() {
    let desk = Desk::new();
    let kinds = [
        ("p.png", MediaType::Png),
        ("j.jpg", MediaType::Jpeg),
        ("g.gif", MediaType::Gif),
        ("w.webp", MediaType::Webp),
    ];
    let files = kinds.map(|(path, kind)| (path, kind, encoded(&picture(3, 2), kind)));
    for (path, _kind, bytes) in &files {
        desk.put(path, bytes);
    }
    let tools = desk.tools(true);

    for (path, kind, bytes) in files {
        let output = call(&tools, "image", json!({"path": path})).await;

        assert_eq!(
            output.text,
            format!(
                "Attached {path} ({} bytes, {}) for your next step",
                bytes.len(),
                kind.media_type()
            )
        );
        let image = single_media(&output, path);
        assert_eq!(image.media_type, kind, "{path}");
        assert_eq!(image.data.as_ref(), bytes.as_slice(), "{path}");
    }
}

/// A picture at the bound is not scaled: the model gets the file's bytes.
#[tokio::test]
async fn an_image_within_the_bound_passes_untouched() {
    let desk = Desk::new();
    let bytes = encoded(&picture(MAX_SIDE, 8), MediaType::Png);
    desk.put("wide.png", &bytes);
    let tools = desk.tools(true);

    let output = call(&tools, "image", json!({"path": "wide.png"})).await;

    assert_eq!(
        output.text,
        format!(
            "Attached wide.png ({} bytes, image/png) for your next step",
            bytes.len()
        )
    );
    let image = single_media(&output, "wide.png");
    assert_eq!(image.data.as_ref(), bytes.as_slice());
}

/// A picture longer than the bound is scaled to fit, its aspect ratio kept.
#[tokio::test]
async fn an_image_over_the_bound_is_resized_to_2048() {
    let desk = Desk::new();
    desk.put("wide.png", encoded(&picture(4096, 1024), MediaType::Png));
    let tools = desk.tools(true);

    let output = call(&tools, "image", json!({"path": "wide.png"})).await;

    let image = single_media(&output, "wide.png");
    assert_eq!(image.media_type, MediaType::Png);
    assert_eq!(dimensions(&image.data, ImageFormat::Png), (2048, 512));
    assert_eq!(
        output.text,
        format!(
            "Attached wide.png ({} bytes, image/png, scaled from 4096x1024 to 2048x512) for your \
             next step",
            image.data.len()
        )
    );
}

/// A scaled PNG, JPEG or WebP is written again as its own kind; a scaled GIF
/// is written as a PNG.
#[tokio::test]
async fn a_scaled_image_keeps_its_kind_but_a_gif_becomes_a_png() {
    let desk = Desk::new();
    let kinds = [
        ("p.png", MediaType::Png, MediaType::Png, ImageFormat::Png),
        ("j.jpg", MediaType::Jpeg, MediaType::Jpeg, ImageFormat::Jpeg),
        ("g.gif", MediaType::Gif, MediaType::Png, ImageFormat::Png),
        (
            "w.webp",
            MediaType::Webp,
            MediaType::Webp,
            ImageFormat::WebP,
        ),
    ];
    for (path, kind, _written, _format) in kinds {
        desk.put(path, encoded(&picture(MAX_SIDE * 2, 8), kind));
    }
    let tools = desk.tools(true);

    for (path, _kind, written, format) in kinds {
        let output = call(&tools, "image", json!({"path": path})).await;

        let image = single_media(&output, path);
        assert_eq!(image.media_type, written, "{path}");
        assert_eq!(dimensions(&image.data, format), (MAX_SIDE, 4), "{path}");
        assert!(
            output.text.contains(written.media_type()),
            "{path}: {}",
            output.text
        );
    }
}

#[tokio::test]
async fn an_image_that_does_not_decode_is_refused() {
    let desk = Desk::new();
    let files: [(&str, &[u8], &str); 4] = [
        (
            "bad.png",
            b"\x89PNG\r\n\x1a\nnot a header, not pixels",
            "PNG",
        ),
        ("bad.jpg", b"\xff\xd8\xffnot a header, not pixels", "JPEG"),
        ("bad.gif", b"GIF8not a header, not pixels", "GIF"),
        (
            "bad.webp",
            b"RIFF\x20\x00\x00\x00WEBPnot a chunk, not pixels",
            "WebP",
        ),
    ];
    for (path, bytes, _named) in files {
        desk.put(path, bytes);
    }
    let tools = desk.tools(true);

    for (path, _bytes, named) in files {
        let output = call(&tools, "image", json!({"path": path})).await;

        assert_eq!(
            output.text,
            format!("[not_an_image] {path} does not decode as a {named} image")
        );
        assert_eq!(output.media, [], "{path}");
    }
}

/// An ICC profile of `space`, the four bytes its header names its data's
/// colour space with: a header and nothing else, which is all a decoder
/// reads of it.
fn profile(space: [u8; 4]) -> Vec<u8> {
    let mut profile = vec![0; 128];
    profile.splice(16..20, space);
    profile
}

/// `pixels` as a PNG carrying `icc_profile` and `exif`.
fn described(pixels: &RgbaImage, icc_profile: Vec<u8>, exif: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (width, height) = pixels.dimensions();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder
        .set_icc_profile(icc_profile)
        .expect("PNG takes a profile");
    encoder.set_exif_metadata(exif).expect("PNG takes EXIF");
    encoder
        .write_image(pixels.as_raw(), width, height, ExtendedColorType::Rgba8)
        .expect("a PNG");
    bytes
}

/// The ICC profile and EXIF data `bytes`, a PNG, carries.
fn carried(bytes: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut decoder =
        ::image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes)).expect("a PNG");
    (
        ::image::ImageDecoder::icc_profile(&mut decoder).expect("its profile reads"),
        ::image::ImageDecoder::exif_metadata(&mut decoder).expect("its EXIF reads"),
    )
}

/// A scaled picture keeps its EXIF, which holds its orientation, and an RGB
/// colour profile; a profile of any other colour space no longer describes
/// the RGBA pixels written, so it is dropped.
#[tokio::test]
async fn a_scaled_image_keeps_its_exif_and_only_an_rgb_profile() {
    let desk = Desk::new();
    let exif = b"MM\x00\x2a\x00\x00\x00\x08\x00\x00".to_vec();
    let rgb = profile(*b"RGB ");
    let pixels = picture(MAX_SIDE * 2, 8);
    desk.put("rgb.png", described(&pixels, rgb.clone(), exif.clone()));
    desk.put(
        "gray.png",
        described(&pixels, profile(*b"GRAY"), exif.clone()),
    );
    let tools = desk.tools(true);

    let kept = call(&tools, "image", json!({"path": "rgb.png"})).await;
    let dropped = call(&tools, "image", json!({"path": "gray.png"})).await;

    let kept = single_media(&kept, "rgb.png");
    let dropped = single_media(&dropped, "gray.png");
    assert_eq!(dimensions(&kept.data, ImageFormat::Png), (MAX_SIDE, 4));
    assert_eq!(carried(&kept.data), (Some(rgb), Some(exif.clone())));
    assert_eq!(carried(&dropped.data), (None, Some(exif)));
}

/// A heavy PNG that still exceeds the 5 MiB Base64 cap after scaling is
/// automatically re-encoded as JPEG so it reaches the model within budget,
/// while an image that still cannot fit a tighter byte cap is refused.
#[tokio::test]
async fn an_oversized_png_auto_compresses_and_an_unfit_cap_is_refused() {
    let desk = Desk::new();
    let bytes = encoded(&noise(MAX_SIDE + 1, 900), MediaType::Png);
    assert!(
        bytes.len() > IMAGE_MAX && bytes.len() <= ONE_READ,
        "the source is over the cap and within one read: {}",
        bytes.len()
    );
    desk.put("noise.png", bytes);
    let tools = desk.tools(true);

    let output = call(&tools, "image", json!({"path": "noise.png"})).await;
    let image = single_media(&output, "noise.png");
    assert_eq!(image.media_type, MediaType::Jpeg);
    assert!(
        image.data.len().div_ceil(3) * 4 <= IMAGE_MAX,
        "auto-compressed JPEG stays under 5 MiB Base64: {} raw",
        image.data.len()
    );
    assert!(output.text.contains("image/jpeg"), "{}", output.text);

    // When even aggressive JPEG compression cannot fit a tight cap, refuse cleanly.
    let tight_config = ToolsConfig::new(["image"]).expect("image tool");
    let tight_tools = Tools::builder()
        .with_env(&desk.env)
        .with_image_input(true)
        .with_limits(guffbolt::tools::Limits {
            max_image_bytes: 64,
            ..guffbolt::tools::Limits::DEFAULT
        })
        .build(&tight_config)
        .expect("tight tools");
    let refused = call(&tight_tools, "image", json!({"path": "noise.png"})).await;
    assert_eq!(code(&refused), Some("file_too_large"));
    assert_eq!(refused.media, []);
}

#[tokio::test]
async fn image_refuses_a_wire_without_images_and_a_file_that_is_not_one() {
    let desk = Desk::new();
    desk.put("p.png", b"\x89PNG\r\n\x1a\n");
    desk.put("t.txt", "plain text");
    desk.put("riff.wav", b"RIFF\x00\x00\x00\x00WAVEfmt ");
    desk.put("empty.png", "");
    let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
    big.resize(ONE_READ + 1, 0);
    desk.put("big.png", big);
    let blind = desk.tools(false);
    let tools = desk.tools(true);

    let no_wire = call(&blind, "image", json!({"path": "p.png"})).await;
    let text = call(&tools, "image", json!({"path": "t.txt"})).await;
    let wave = call(&tools, "image", json!({"path": "riff.wav"})).await;
    let empty = call(&tools, "image", json!({"path": "empty.png"})).await;
    let large = call(&tools, "image", json!({"path": "big.png"})).await;
    let missing = call(&tools, "image", json!({"path": "nowhere.png"})).await;
    let outside = call(&tools, "image", json!({"path": "../p.png"})).await;

    assert_eq!(
        no_wire.text,
        "[image_input_unavailable] this model's wire takes no image in a tool result"
    );
    assert_eq!(
        text.text,
        "[not_an_image] t.txt is not a PNG, JPEG, GIF or WebP image"
    );
    assert_eq!(
        wave.text,
        "[not_an_image] riff.wav is not a PNG, JPEG, GIF or WebP image"
    );
    assert_eq!(
        empty.text,
        "[not_an_image] empty.png is not a PNG, JPEG, GIF or WebP image"
    );
    assert_eq!(
        large.text,
        "[file_too_large] big.png is longer than 8388608 bytes"
    );
    assert_eq!(code(&missing), Some("file_not_found"));
    assert_eq!(code(&outside), Some("path_not_allowed"));
    assert_eq!(large.media, []);
}
