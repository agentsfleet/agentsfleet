//! A completed reply can name independently stored files in first-reference order.
use serde::{Deserialize, Serialize};

/// A transport block fits the guest read even on a runner tuned down to one MiB.
pub const BLOCK_BYTES: u64 = 1024 * 1024;

/// Screenshots fit the browser tool's existing media transport.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Metadata bound to a single reported answer. No payload enters the report.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Original answer position.
    #[garde(range(max = 9_223_372_036_854_775_807_u64))]
    pub slot: u64,
    /// Successful producing tool.
    #[garde(range(min = 1, max = 9_223_372_036_854_775_807_u64))]
    pub call_number: u64,
    /// Full path from the answer.
    #[garde(length(bytes, min = 12, max = 1024))]
    pub reference: String,
    /// Original file size, stored as a Postgres bigint.
    #[garde(range(max = 9_223_372_036_854_775_807_u64))]
    pub size_bytes: u64,
    /// Digest of the entire verified version.
    #[garde(pattern(r"^[0-9a-f]{64}$"))]
    pub sha256: String,
}

/// Prefix of a runner request, terminated by LF and followed by raw payload.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    /// Issued run fence.
    pub fencing_token: u64,
    /// Report position.
    pub slot: u64,
    /// Operation and optional start of the next block.
    pub action: Action,
}

/// Requests operate on an already bound file.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Resume at the authoritative cursor.
    Probe,
    /// Publish the next contiguous block.
    Append(u64),
    /// Retries exhausted. Keep the local copy for a user retry.
    Interrupt,
}

/// Result of a runner operation.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Verified prefix length.
    pub received_bytes: u64,
    /// File lifecycle.
    pub state: State,
}

/// Status shared by the worker and chat.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for a committed report.
    Preparing,
    /// Eligible for the next block.
    Uploading,
    /// Verified and available.
    Ready,
    /// Waiting for an explicit retry.
    Interrupted,
    /// Explicitly cancelled.
    Cancelled,
    /// Local staging window passed.
    Expired,
}

/// A user action on one unfinished transfer.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Discard the transfer.
    Cancel,
    /// Wake a paused transfer.
    Retry,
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
    /// Current state and durable byte offset.
    pub progress: Progress,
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

impl std::fmt::Debug for Manifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Manifest")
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
