//! Shared immutable-object registration; ownership is supplied by the task or event transaction.

use crate::{
    Result,
    durable_task::{DurableTaskRefusal, storage::CheckpointKeys},
    run::Runs,
};
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::{CheckpointCipher, CheckpointPlaintext};
use serde::Serialize;

/// Typed storage scope for a checkpoint object (`M265_002` KS5): either an
/// external repository (`github:<id>`) or an internal `UUIDv7` scope (`fleet_id`
/// for API-only tasks, `turn_id` for turns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectScope<'a> {
    Repository(&'a str),
    Scope(&'a Uuid7),
}

impl<'a> ObjectScope<'a> {
    pub(crate) const fn columns(self) -> (Option<&'a str>, Option<&'a Uuid7>) {
        match self {
            Self::Repository(repository) => (Some(repository), None),
            Self::Scope(scope_id) => (None, Some(scope_id)),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Registration<'a> {
    pub(crate) scope: ObjectScope<'a>,
    pub(crate) format: i32,
    /// The cipher the owning plan recorded: its objects are sealed under it.
    pub(crate) cipher: CheckpointCipher,
}

#[derive(Serialize)]
pub(crate) struct NewObject {
    id: Uuid7,
    repository: Option<String>,
    scope_id: Option<Uuid7>,
    content_identity: String,
    plaintext_digest: String,
    pub(crate) plaintext_size: i64,
    pub(crate) kind: String,
    format_version: i32,
    cipher: &'static str,
    pub(crate) accounted_bytes: i64,
    object_nonce: String,
}

/// One object row: its identity under the workspace's key, and a random nonce
/// of its own, because every object of the workspace is sealed under that key.
pub(crate) fn prepare(
    runs: &Runs,
    keys: &CheckpointKeys,
    registration: Registration<'_>,
    descriptor: &CheckpointPlaintext,
    content: &str,
) -> Result<NewObject> {
    let nonce = keys.nonce()?;
    let (plaintext_size, accounted_bytes) = sizes(descriptor.size, registration.cipher)?;
    let (repository, scope_id) = match registration.scope {
        ObjectScope::Repository(repository) => (Some(repository.to_owned()), None),
        ObjectScope::Scope(scope_id) => (None, Some(scope_id.clone())),
    };
    Ok(NewObject {
        id: runs.entropy().uuid7(clock::now())?,
        repository,
        scope_id,
        content_identity: content.to_owned(),
        plaintext_digest: descriptor.sha256.clone(),
        plaintext_size,
        kind: descriptor.kind.clone(),
        format_version: registration.format,
        cipher: registration.cipher.into(),
        accounted_bytes,
        object_nonce: format!("\\x{}", hex::encode(nonce)),
    })
}

/// A plaintext of `size` bytes as stored, and the sealed bytes its upload
/// allowance is charged: the most its stored form can take, the plaintext
/// uncompressed, whatever its cipher adds and the byte naming the form
/// (`af_chunk_store::stored_ceiling`). Either past a `BIGINT` exhausts the
/// limit.
fn sizes(size: u64, cipher: CheckpointCipher) -> Result<(i64, i64)> {
    let plaintext = i64::try_from(size).map_err(|_overflow| DurableTaskRefusal::LimitExhausted)?;
    let accounted = i64::try_from(af_chunk_store::stored_ceiling(size, cipher))
        .map_err(|_overflow| DurableTaskRefusal::LimitExhausted)?;
    Ok((plaintext, accounted))
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test: a size the helper should answer fails the test loudly"
)]
mod tests {
    use af_core::error_code;
    use af_wire::durable_task::CheckpointCipher;

    use super::sizes;

    // Value: protects=an object's stored and charged sizes are the plaintext and
    // the most its stored form takes, the plaintext plus what its cipher adds
    // and the form's byte; fails_when=the tag is dropped from an encrypted
    // charge, charged to a plain object, the form's byte is dropped, or either
    // is added to the stored size; why_new=the size pair had no direct case;
    // seam=the private size helper registration calls; no_claim=sealing.
    #[test]
    fn an_object_is_charged_its_plaintext_what_its_cipher_adds_and_its_form() {
        let tag = i64::try_from(af_crypto::TAG_LEN).expect("the tag is sixteen bytes");
        let sealed = sizes(5, CheckpointCipher::Aes256Gcm).expect("a small object fits");
        assert_eq!(sealed, (5, 5 + tag + 1));
        let plain = sizes(5, CheckpointCipher::Plain).expect("a small object fits");
        assert_eq!(plain, (5, 5 + 1));
    }

    // Value: protects=a size the ledger cannot hold exhausts the limit instead of
    // wrapping or panicking; fails_when=either conversion stops refusing, or the
    // form's addition overflows unchecked; why_new=both refusals had no case;
    // seam=the private size helper registration calls; no_claim=garde's bound.
    #[test]
    fn a_size_past_a_bigint_exhausts_the_limit() {
        let largest = i64::MAX.unsigned_abs();
        for size in [u64::MAX, largest + 1, largest] {
            let refused = sizes(size, CheckpointCipher::Aes256Gcm)
                .expect_err("no BIGINT holds the sealed size");
            assert_eq!(
                refused.code(),
                error_code::DURABLE_TASK_LIMIT_EXHAUSTED,
                "{size}"
            );
        }
        sizes(largest - 1, CheckpointCipher::Plain).expect("a plain object adds its form's byte");
    }
}
