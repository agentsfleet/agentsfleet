//! HTTP filename encoding and strict URL escape validation.
use std::borrow::Cow;

/// A broken percent escape or decoded text that is not UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrokenEscape;

fn validate(raw: &str) -> Result<(), BrokenEscape> {
    for escaped in raw.as_bytes().split(|byte| *byte == b'%').skip(1) {
        if !escaped
            .get(..2)
            .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
        {
            return Err(BrokenEscape);
        }
    }
    Ok(())
}

/// Decodes a path value, preserving literal `+` and arbitrary decoded bytes.
///
/// # Errors
/// Refuses incomplete or non-hex percent escapes.
pub fn decode_bytes(raw: &str) -> Result<Vec<u8>, BrokenEscape> {
    validate(raw)?;
    Ok(percent_encoding::percent_decode_str(raw).collect())
}

/// Decodes one form name or value, treating literal `+` as a space.
///
/// # Errors
/// Refuses malformed percent escapes and invalid UTF-8.
pub fn decode_form(raw: &str) -> Result<Cow<'_, str>, BrokenEscape> {
    validate(raw)?;
    if raw.contains('+') {
        percent_encoding::percent_decode_str(&raw.replace('+', " "))
            .decode_utf8()
            .map(|decoded| Cow::Owned(decoded.into_owned()))
            .map_err(|_invalid| BrokenEscape)
    } else {
        percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .map_err(|_invalid| BrokenEscape)
    }
}

/// Encode only a safe leaf in the UTF-8 filename parameter (RFC 8187).
/// Browsers that require ASCII get a fixed fallback.
#[must_use]
pub fn attachment_disposition(name: Option<&str>) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'.').remove(b'_').remove(b'-');
    let mut leaf = name
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned();
    leaf.retain(|ch| !ch.is_control());
    let filename = match leaf.trim() {
        "" | "." | ".." => "download",
        safe => safe,
    };
    let encoded = utf8_percent_encode(filename, ESCAPE);
    format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use super::attachment_disposition as disposition;

    #[test]
    fn disposition_keeps_only_a_header_safe_leaf() {
        let value = disposition(Some("../dir\\résumé \"1\"\r\n.pdf"));
        assert!(value.ends_with("UTF-8''r%C3%A9sum%C3%A9%20%221%22.pdf"));
        assert_eq!(disposition(None), disposition(Some("..")));
    }
}
