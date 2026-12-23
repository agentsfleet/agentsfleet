//! Copy one immutable version in bounded blocks while the guest is still alive.
use af_crypto::digest::Sha256;
use af_guest_wire::protocol::ArtifactVersion;
use af_secrets::{RunCredentials, Scrub};
use af_wire::policy::ExecutionPolicy;
use afr_guest_client::GuestAgent;
use std::fmt::Write as _;
use tokio::io::{AsyncWrite, AsyncWriteExt as _};
use zeroize::Zeroizing;

const KEY: &str = "PRIVATE KEY-----";

/// Retain enough raw bytes for the longest possible match, including a
/// multibyte secret split across two blocks. NUL is normal in images and ZIPs.
pub(super) struct Filter {
    scrub: Scrub,
    overlap: usize,
}

impl Filter {
    pub(super) fn new(policy: &ExecutionPolicy<'_>) -> Option<Self> {
        // Binary scanning splits at NUL. Refuse capture if that could split
        // a credential, including any derived value registered with Scrub.
        let width = |text: &str| (!text.contains('\0')).then_some(text.len());
        let mut overlap = width(&policy.api_key)?.max(KEY.len());
        for (_, value) in RunCredentials::new(policy.secrets_map.as_ref()).values() {
            overlap = overlap.max(width(value.as_ref())?);
        }
        Some(Self {
            scrub: Scrub::new(policy).ok()?,
            overlap,
        })
    }

    pub(super) fn accepts(&self, bytes: &[u8]) -> bool {
        bytes
            .split(|b| *b == 0)
            .filter(|part| !part.is_empty())
            .all(|part| {
                let text = String::from_utf8_lossy(part);
                !text.contains(KEY) && self.scrub.text(&text) == text
            })
    }
}

pub(super) struct Snapshot {
    pub(super) size: u64,
    pub(super) sha256: String,
}

pub(super) async fn screenshot(
    filter: &Filter,
    bytes: &[u8],
    dest: &mut (impl AsyncWrite + Unpin + Send),
) -> Option<Snapshot> {
    if bytes.len() > af_wire::artifact::MAX_BYTES || !filter.accepts(bytes) {
        return None;
    }
    dest.write_all(bytes).await.ok()?;
    Some(Snapshot {
        size: u64::try_from(bytes.len()).ok()?,
        sha256: af_core::etag::sha256_hex(bytes),
    })
}

pub(super) async fn copy(
    agent: &dyn GuestAgent,
    path: &str,
    expected: Option<&[u8]>,
    filter: &Filter,
    dest: &mut (impl AsyncWrite + Unpin + Send),
    capacity: u64,
) -> Option<Snapshot> {
    let mut version: Option<ArtifactVersion> = None;
    let mut offset = 0_u64;
    let mut digest = Sha256::new();
    let mut tail = Zeroizing::new(Vec::<u8>::new());
    let limit = agent
        .sizes()
        .max_read_bytes
        .min(af_wire::artifact::BLOCK_BYTES);
    loop {
        let block = agent.read_artifact(path, offset, limit).await.ok()?;
        let size = block.version.size;
        let length = u64::try_from(block.content.len()).ok()?;
        let end = offset.checked_add(length)?;
        if block.version != *version.get_or_insert(block.version)
            || size > capacity
            || end > size
            || length > limit
            || (length == 0 && offset < size)
        {
            return None;
        }
        if let Some(original) = expected
            && (u64::try_from(original.len()).ok()? != size
                || original.get(usize::try_from(offset).ok()?..usize::try_from(end).ok()?)?
                    != block.content.as_ref())
        {
            return None;
        }
        tail.extend_from_slice(&block.content);
        if !filter.accepts(&tail) {
            return None;
        }
        let consumed = tail.len().saturating_sub(filter.overlap);
        tail.drain(..consumed);
        digest.update(&block.content);
        dest.write_all(&block.content).await.ok()?;
        offset = end;
        if offset == size {
            break;
        }
    }
    let mut sha256 = String::new();
    for b in digest.finish() {
        write!(sha256, "{b:02x}").ok()?;
    }
    Some(Snapshot {
        size: offset,
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::{Filter, copy};
    use crate::test_support::{FLEET_ID, RUN_ID, artifact_reader, payload};
    #[tokio::test]
    async fn artifact_blocks_pin_one_version_and_scan_across_seams() -> Result<(), &'static str> {
        let guest = artifact_reader();
        let mut policy = payload(RUN_ID, FLEET_ID).policy;
        let credential = "private-test-marker-longer-than-key";
        policy.secrets_map = Some(serde_json::json!({"demo": {"token": credential}}));
        let filter = Filter::new(&policy).ok_or("filter")?;
        assert!(filter.overlap >= credential.len());
        assert!(!filter.accepts(credential.as_bytes()));
        policy.secrets_map = Some(serde_json::json!({"demo": {"token": "left\0right"}}));
        assert!(Filter::new(&policy).is_none());
        policy.secrets_map = None;
        policy.api_key = "left\0right".into();
        assert!(Filter::new(&policy).is_none());
        let mut sink = tokio::io::sink();
        let png = b"\x89PNG\0\0\x01";
        let mut picture = Vec::new();
        let captured = super::screenshot(&filter, png, &mut picture)
            .await
            .ok_or("image")?;
        assert_eq!(picture, png);
        assert_eq!(captured.sha256, af_core::etag::sha256_hex(png));
        assert!(
            super::screenshot(&filter, b"\0PRIVATE KEY-----", &mut sink)
                .await
                .is_none()
        );
        let output = copy(&guest, "report-large", None, &filter, &mut sink, u64::MAX)
            .await
            .ok_or("read")?;
        assert_eq!(output.size, 9 * 1024 * 1024 + 1);
        assert_eq!(
            output.sha256,
            af_core::etag::sha256_hex(&vec![42; 9 * 1024 * 1024 + 1])
        );
        assert!(
            copy(&guest, "report-large", None, &filter, &mut sink, 1024)
                .await
                .is_none()
        );
        // Same size as the original write, different bytes.
        assert!(
            copy(
                &guest,
                "report-1.csv",
                Some(b"other"),
                &filter,
                &mut sink,
                5
            )
            .await
            .is_none()
        );
        for path in ["report-secret", "report-changed", "report-16.csv"] {
            assert!(
                copy(&guest, path, None, &filter, &mut sink, u64::MAX)
                    .await
                    .is_none(),
                "{path}"
            );
        }
        Ok(())
    }
}
