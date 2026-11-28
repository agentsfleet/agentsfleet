//! The sources a test's volume reads from: one that seals each chunk and
//! checks it as a restore does, and one that fails as it is told to.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use af_chunk_store::{ChunkSource, Result, Stored, unavailable};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointObject, CheckpointObjectStatus, CheckpointPlaintext,
};
use base64::Engine as _;
use zeroize::Zeroizing;

use super::fresh;

/// The workspace every object is sealed for.
const WORKSPACE: &str = "019f0000-0000-7000-8000-000000000001";
const KEY: [u8; af_crypto::KEY_LEN] = [7; af_crypto::KEY_LEN];
const NONCE: [u8; af_crypto::NONCE_LEN] = [4; af_crypto::NONCE_LEN];

/// A source holding only ciphertext, each object opened through the store's
/// own check against what was registered for it.
#[derive(Debug, Default)]
pub(super) struct Sealed {
    objects: Mutex<HashMap<String, (CheckpointObject, Vec<u8>)>>,
    reads: AtomicU64,
}

impl Sealed {
    /// Seals `plaintext` and registers it; the object it is stored as.
    pub(super) fn store(&self, plaintext: &[u8]) -> String {
        let id = fresh().to_string();
        let mut registration = CheckpointObject {
            object_id: id.clone(),
            repository: "owner/repository".to_owned(),
            plaintext: CheckpointPlaintext {
                sha256: af_core::etag::sha256_hex(plaintext),
                size: plaintext.len() as u64,
                kind: "file".to_owned(),
            },
            status: CheckpointObjectStatus::Missing,
            cipher: CheckpointCipher::default(),
            nonce: Some(base64::prelude::BASE64_STANDARD.encode(NONCE)),
            data_key: Some(base64::prelude::BASE64_STANDARD.encode(KEY)),
            ciphertext_sha256: None,
            ciphertext_length: None,
            transfer: None,
        };
        let workspace = Uuid7::parse(WORKSPACE).unwrap();
        let sealed = af_chunk_store::seal(
            &workspace,
            &mut registration.clone(),
            Zeroizing::new(plaintext.to_vec()),
        )
        .unwrap();
        registration.ciphertext_sha256 = Some(af_core::etag::sha256_hex(&sealed));
        registration.ciphertext_length = Some(sealed.len() as u64);
        self.held().insert(id.clone(), (registration, sealed));
        id
    }

    /// Flips one byte of `object`'s ciphertext, as a bucket that changed it.
    pub(super) fn tamper(&self, object: &str) {
        let mut held = self.held();
        let (_, ciphertext) = held.get_mut(object).unwrap();
        ciphertext
            .iter_mut()
            .skip(17)
            .take(1)
            .for_each(|byte| *byte ^= 0x40);
    }

    /// How many objects it was asked for.
    pub(super) fn reads(&self) -> u64 {
        self.reads.load(Ordering::SeqCst)
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<String, (CheckpointObject, Vec<u8>)>> {
        self.objects.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait::async_trait]
impl ChunkSource for Sealed {
    async fn tree(&self, _id: &Uuid7) -> Result<Stored> {
        Err(unavailable(af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE))
    }

    async fn read(&self, object: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let (mut registration, ciphertext) = self.held().get(object).cloned().unwrap();
        let workspace = Uuid7::parse(WORKSPACE).unwrap();
        let opened = af_chunk_store::open(&workspace, &mut registration, ciphertext)?;
        Ok(Zeroizing::new(opened.expose().to_vec()))
    }
}

/// A source that answers each object with what it was told to, running a
/// step of the test's first: a custody that was refused, or a chunk of the
/// wrong length.
pub(super) struct Scripted {
    answers: HashMap<String, std::result::Result<Vec<u8>, ()>>,
    before: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl std::fmt::Debug for Scripted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scripted").finish_non_exhaustive()
    }
}

impl Scripted {
    /// A source answering `object` with `answer`: bytes, or a refusal as a
    /// custody the daemon ended answers.
    pub(super) fn answering(object: &str, answer: std::result::Result<Vec<u8>, ()>) -> Self {
        Self {
            answers: HashMap::from([(object.to_owned(), answer)]),
            before: Mutex::new(None),
        }
    }

    /// The same source, running `step` once before its first answer.
    pub(super) fn after(self, step: impl FnOnce() + Send + 'static) -> Self {
        Self {
            before: Mutex::new(Some(Box::new(step))),
            ..self
        }
    }
}

#[async_trait::async_trait]
impl ChunkSource for Scripted {
    async fn tree(&self, _id: &Uuid7) -> Result<Stored> {
        Err(unavailable(af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE))
    }

    async fn read(&self, object: &str) -> Result<Zeroizing<Vec<u8>>> {
        let step = self
            .before
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(step) = step {
            step();
        }
        match self.answers.get(object) {
            Some(Ok(bytes)) => Ok(Zeroizing::new(bytes.clone())),
            _refused => Err(unavailable(af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE)),
        }
    }
}
