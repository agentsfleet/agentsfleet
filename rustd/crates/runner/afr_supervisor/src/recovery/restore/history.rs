//! Reconstruct the ordered history under its own fresh authorization.
use super::{Result, SecretBytes, Session, Zeroizing, error};
use crate::recovery::session::Chunk;

pub(super) fn append_chunk(history: &mut Zeroizing<Vec<u8>>, bytes: Chunk) {
    // A single private chunk is already the complete wiping buffer. A
    // repeated object can still have other readers in this window.
    if history.is_empty() {
        *history = std::sync::Arc::try_unwrap(bytes).map_or_else(
            |shared| Zeroizing::new(shared.expose().to_vec()),
            SecretBytes::into_zeroizing,
        );
    } else {
        history.extend_from_slice(bytes.expose());
    }
}

impl Session<'_> {
    pub(super) async fn history(&mut self, ids: Vec<String>) -> Result<SecretBytes> {
        self.authorized.expect(ids.clone());
        let mut history = Zeroizing::new(Vec::new());
        let mut digests = Vec::new();
        for batch in ids.chunks(af_chunk_store::READ_WINDOW) {
            let chunks = self.download_batch(batch).await?;
            for (id, bytes) in batch.iter().zip(chunks) {
                digests.push((
                    id.clone(),
                    af_core::etag::sha256_hex(bytes.expose()),
                    crate::byte_count(bytes.expose().len()),
                ));
                append_chunk(&mut history, bytes);
            }
        }
        let root = af_crypto::checkpoint_digest::history_root(
            digests
                .iter()
                .map(|(id, digest, size)| (id.as_str(), digest.as_str(), *size)),
        );
        if self.plan.history_digest.as_deref() != Some(root.as_str()) {
            return Err(error::config("checkpoint history root mismatch"));
        }
        Ok(SecretBytes::new(std::mem::take(&mut *history)))
    }
}
