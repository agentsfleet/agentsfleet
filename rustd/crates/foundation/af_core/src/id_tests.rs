//! Internal unit tests for [`Uuid7`] visitor expectations and hex decoding.

use super::{Uuid7, hex_nibble};

#[test]
fn non_string_json_reports_expected_uuid7_format() {
    let error = serde_json::from_str::<Uuid7>("42").err();
    assert!(
        error.as_ref().is_some_and(|err| err
            .to_string()
            .contains("canonical lowercase UUIDv7 string")),
        "{error:?}"
    );
}

#[test]
fn hex_nibble_defaults_invalid_bytes_to_zero() {
    assert_eq!(hex_nibble(b'0'), 0);
    assert_eq!(hex_nibble(b'9'), 9);
    assert_eq!(hex_nibble(b'a'), 10);
    assert_eq!(hex_nibble(b'f'), 15);
    assert_eq!(hex_nibble(b'z'), 0);
}
