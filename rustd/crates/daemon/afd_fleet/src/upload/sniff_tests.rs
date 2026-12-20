use super::*;

const MINIMAL_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
];
const MINIMAL_PDF: &[u8] = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n";

#[test]
fn a_declared_picture_that_is_not_one_is_stored_as_plain_bytes() {
    // Non-UTF-8 binary bytes claiming to be image/png must become application/octet-stream.
    let garbage = [0xFF, 0xFE, 0x00, 0x80, 0x81, 0x82];
    assert_eq!(detect_media_type(&garbage, Some("image/png")), OCTET_STREAM);

    // Real PNG bytes claiming to be text/plain must be proven as image/png.
    assert_eq!(
        detect_media_type(MINIMAL_PNG, Some("text/plain")),
        "image/png"
    );

    // Real PDF bytes claiming to be application/octet-stream must be proven as application/pdf.
    assert_eq!(
        detect_media_type(MINIMAL_PDF, Some("application/octet-stream")),
        "application/pdf"
    );

    // Valid UTF-8 declared empty or application/octet-stream becomes text/plain.
    let utf8 = "hello résumé\n".as_bytes();
    assert_eq!(detect_media_type(utf8, None), TEXT_PLAIN);
    assert_eq!(detect_media_type(utf8, Some("")), TEXT_PLAIN);
    assert_eq!(
        detect_media_type(utf8, Some("application/octet-stream")),
        TEXT_PLAIN
    );

    // Valid UTF-8 declared text/csv (with optional charset param) keeps text/csv.
    assert_eq!(
        detect_media_type(b"a,b\n1,2\n", Some("TEXT/CSV; charset=utf-8")),
        "text/csv"
    );
    // Active/executable text types fall back to text/plain to prevent stored XSS.
    for active in [
        "text/html",
        "text/javascript",
        "text/xml",
        "text/svg+xml",
        "text/bad/sub",
    ] {
        assert_eq!(
            detect_media_type(b"<script>alert(1)</script>", Some(active)),
            TEXT_PLAIN
        );
    }
    // Empty file is valid UTF-8 -> text/plain.
    assert_eq!(detect_media_type(b"", None), TEXT_PLAIN);
}

#[test]
fn upload_ceiling_accepts_exact_20_mib_and_refuses_one_byte_over() {
    assert!(within_upload_ceiling(0));
    assert!(within_upload_ceiling(20 * 1024 * 1024));
    assert!(!within_upload_ceiling(20 * 1024 * 1024 + 1));
}
