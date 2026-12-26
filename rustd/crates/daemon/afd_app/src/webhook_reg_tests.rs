use super::extract_vendor_error_code;

/// Vendor error code extraction accepts `errorCode` / `code` tokens up to 64
/// ASCII identifier bytes and rejects oversized, non-JSON, or unsafe payloads.
#[test]
fn extract_vendor_error_code_handles_valid_and_rejected_bodies() {
    assert_eq!(
        extract_vendor_error_code(r#"{"errorCode":"UNPROCESSABLE_ENTITY"}"#).as_deref(),
        Some("UNPROCESSABLE_ENTITY"),
    );
    assert_eq!(
        extract_vendor_error_code(r#"{"code":"ERR-42.beta"}"#).as_deref(),
        Some("ERR-42.beta"),
    );
    let at_cap = format!(r#"{{"code":"{}"}}"#, "a".repeat(64));
    assert_eq!(
        extract_vendor_error_code(&at_cap).map(|s| s.len()),
        Some(64)
    );
    let over_cap = format!(r#"{{"code":"{}"}}"#, "a".repeat(65));
    assert_eq!(extract_vendor_error_code(&over_cap), None);
    assert_eq!(extract_vendor_error_code(r#"{"code":"has space"}"#), None);
    assert_eq!(extract_vendor_error_code(r#"{"code":"bad/slash"}"#), None);
    assert_eq!(extract_vendor_error_code("not-json"), None);
}
