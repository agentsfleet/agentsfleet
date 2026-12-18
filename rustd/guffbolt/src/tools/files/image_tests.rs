//! Boundaries of encoding resized tool attachments.

use image::DynamicImage;

use super::codec::{Metadata, Scaled, encoded, rewritten};
use super::*;

#[test]
fn a_scaled_picture_keeps_the_bytes_written_by_the_encoder() {
    let scaled = Scaled {
        from: (32, 32),
        to: (8, 8),
    };
    let metadata = Metadata {
        icc_profile: None,
        exif: None,
    };
    let encoded = encoded(
        &DynamicImage::new_rgba8(8, 8),
        PictureFormat::Jpeg,
        metadata,
    );

    let result = rewritten("wide.jpg", PictureFormat::Jpeg, scaled, encoded);

    assert!(matches!(result, Ok(data) if data.starts_with(b"\xFF\xD8")));
}

// Value: an encoder that refuses the scaled picture is the model's
// refusal, naming the kind it was written as and the scaling, never a
// picture sent half-written.
#[test]
fn a_scaled_picture_the_encoder_refuses_is_refused_naming_its_scaling() {
    let scaled = Scaled {
        from: (4096, 1024),
        to: (0, 0),
    };
    let none = Metadata {
        icc_profile: None,
        exif: None,
    };
    let refused = encoded(&DynamicImage::new_rgba8(0, 0), PictureFormat::Jpeg, none);

    let shown = rewritten("wide.jpg", PictureFormat::Jpeg, scaled, refused);

    assert_eq!(
        shown.err().map(|refusal| refusal.text),
        Some(
            "[not_an_image] wide.jpg could not be written again as a JPEG image once scaled \
             from 4096x1024 to 0x0"
                .to_owned()
        )
    );
}

#[test]
fn sniffed_identifies_supported_picture_headers_and_rejects_other_bytes() {
    assert_eq!(sniffed(b"\x89PNG\r\n\x1a\n"), Some(MediaType::Png));
    assert_eq!(sniffed(b"\xFF\xD8\xFF"), Some(MediaType::Jpeg));
    assert_eq!(sniffed(b"GIF89a"), Some(MediaType::Gif));
    assert_eq!(sniffed(b"RIFF\x00\x00\x00\x00WEBP"), Some(MediaType::Webp));
    assert_eq!(sniffed(b"%PDF-1.4"), None);
}
