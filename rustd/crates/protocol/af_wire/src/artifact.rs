//! A completed reply can name independently stored files in first-reference order.
use serde::{Deserialize, Serialize};

/// A transport block fits the guest read even on a runner tuned down to one MiB.
pub const BLOCK_BYTES: u64 = 1024 * 1024;

/// Each output fits a single guest read and one runner work frame, even after encoding.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Runner-only transfer. Never serialize this body into a receipt, log or transcript.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Serialize, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    /// The run's current lease.
    #[garde(range(min = 1))]
    pub fencing_token: u64,
    /// Stable index in the final answer.
    #[garde(range(max = 9_223_372_036_854_775_807_u64))]
    pub slot: u64,
    /// Successful producing tool call on this run.
    #[garde(range(min = 1, max = 9_223_372_036_854_775_807_u64))]
    pub call_number: u64,
    /// Exact decoded workspace reference.
    #[garde(length(bytes, min = 12, max = 1024))]
    pub reference: String,
    /// Digest of the bytes at the trust boundary.
    #[garde(pattern(r"^[0-9a-f]{64}$"))]
    pub sha256: String,
    /// Standard padded base64. Decode before enforcing the binary bound.
    #[garde(length(bytes, max = 11184812))]
    pub data: String,
}

/// Reader-visible binding. No storage addresses or runner credentials.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Opaque identifier used only in the parent turn.
    pub id: String,
    /// Exact link or image destination in this answer.
    pub reference: String,
    /// Verified number of bytes.
    pub size_bytes: u64,
    /// Digest of the original version.
    pub sha256: String,
    /// Whether the bucket write has been verified.
    pub available: bool,
}

/// Return a normalized relative path without accepting paths in private namespaces.
#[must_use]
pub fn relative(reference: &str) -> Option<&str> {
    let path = reference.strip_prefix("/workspace/")?;
    if reference.len() > 1024
        || path.contains(['\\', '%', '?', '#', ':'])
        || path.chars().any(char::is_control)
    {
        return None;
    }
    for part in path.split('/') {
        let lower = part.to_ascii_lowercase();
        if part.is_empty()
            || part.len() > 255
            || part.trim() != part
            || part.starts_with('.')
            || matches!(
                lower.as_str(),
                "id_rsa" | "id_ed25519" | "credentials" | "secrets" | "node_modules"
            )
            || matches!(
                lower.rsplit_once('.').map(|(_, ext)| ext),
                Some("pem" | "key" | "env" | "p12" | "pfx")
            )
        {
            return None;
        }
    }
    Some(path)
}

impl std::fmt::Debug for Publish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Publish")
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn refuses_unsafe_destinations() {
        for path in [
            "../other",
            ".git/config",
            "a/.env",
            "a//x",
            "a%2fx",
            "x\\y",
            "x.key",
            "a?b",
            ".agentsfleet/uploads/x",
        ] {
            assert!(super::relative(&format!("/workspace/{path}")).is_none());
        }
        assert_eq!(
            super::relative("/workspace/東京 notes.csv"),
            Some("東京 notes.csv")
        );
    }
}
