//! Bounded HTTP response body reading and UTF-8 cut-aware decoding.

use reqwest::Response;

/// A response body read up to a byte cap.
#[derive(Debug, Default)]
pub(super) struct Capped {
    pub(super) bytes: Vec<u8>,
    pub(super) truncated: bool,
}

impl Capped {
    pub(super) async fn read(mut response: Response, cap: usize) -> reqwest::Result<Self> {
        let capacity = response
            .content_length()
            .and_then(|len| usize::try_from(len).ok())
            .map_or(0, |len| len.min(cap));
        let mut capped = Self {
            bytes: Vec::with_capacity(capacity),
            truncated: false,
        };
        while let Some(chunk) = response.chunk().await? {
            if !capped.push(&chunk, cap) {
                break;
            }
        }
        Ok(capped)
    }

    /// Keeps what of `chunk` fits under `cap`; `false` once the cap is reached.
    pub(super) fn push(&mut self, chunk: &[u8], cap: usize) -> bool {
        let room = cap.saturating_sub(self.bytes.len());
        let kept = chunk.get(..room).unwrap_or(chunk);
        self.bytes.extend_from_slice(kept);
        self.truncated = kept.len() < chunk.len();
        !self.truncated
    }
}

/// Decodes response bytes as UTF-8, trimming an incomplete trailing codepoint
/// when the byte cap truncated a valid UTF-8 stream rather than marking it lossy.
pub(super) fn decode_body(bytes: Vec<u8>, truncated: bool) -> (String, bool) {
    match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(invalid) => {
            if truncated && invalid.utf8_error().error_len().is_none() {
                let valid = invalid.utf8_error().valid_up_to();
                let mut trimmed = invalid.into_bytes();
                trimmed.truncate(valid);
                if let Ok(text) = String::from_utf8(trimmed) {
                    return (text, false);
                }
                return (String::new(), true);
            }
            (
                String::from_utf8_lossy(invalid.as_bytes()).into_owned(),
                true,
            )
        }
    }
}
