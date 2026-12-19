//! A chunk sealed for the bucket, and the check a stored object passes before
//! a restore uses one byte of it.
//!
//! Each object is sealed and opened under the workspace's key the daemon hands
//! over with its authorization, by the cipher the daemon recorded for it. The
//! key rides the registration once: sealing or opening takes it out, so it is
//! never used twice from one handover. A chunk is compressed before it is
//! sealed when that shrinks it, and its stored form says which
//! (`form.rs`).
//!
//! ```text
//!   seal: registration ─► compress ─► seal(scope, form) ─► sealed ‖ form
//!   open: digest, length ─► form ─► open(scope, form) ─► decompress ─► plaintext
//! ```

use af_core::id::Uuid7;
use af_crypto::{
    checkpoint::{Aes256Gcm, CheckpointScope, ChunkCipher, Plain},
    secret::SecretBytes,
};
use af_wire::durable_task::{CHECKPOINT_OBJECT_BYTES, CheckpointCipher, CheckpointObject};
use base64::Engine as _;
use zeroize::Zeroizing;

use crate::error::{Result, encoding, refused};
use crate::form::{self, FORM_BYTES, Form};

/// The largest stored object: a full chunk that did not compress, the tag the
/// encrypting cipher adds, and the byte naming its stored form.
pub const MAX_OBJECT_BYTES: u64 = CHECKPOINT_OBJECT_BYTES + af_crypto::TAG_LEN as u64 + FORM_BYTES;

// The wire bounds a stored length at this ceiling without depending on the
// cipher crates, so it names the same sum.
const _: () = assert!(MAX_OBJECT_BYTES == af_wire::durable_task::CHECKPOINT_STORED_OBJECT_BYTES);

/// The manifest format every object is bound to.
const FORMAT_VERSION: u32 = af_wire::durable_task::CHECKPOINT_FORMAT;

/// The implementation the daemon recorded for an object: a save seals with it
/// and a restore opens with it, whatever the deployment's setting is now.
#[must_use]
pub fn cipher(named: CheckpointCipher) -> &'static dyn ChunkCipher {
    match named {
        CheckpointCipher::Aes256Gcm => &Aes256Gcm,
        CheckpointCipher::Plain => &Plain,
    }
}

/// The most a chunk of `plaintext` bytes stores as under `named`.
///
/// That is the chunk uncompressed, what its cipher adds, and its stored
/// form's byte. A save is charged this before it knows how well its chunks
/// compress.
#[must_use]
pub fn stored_ceiling(plaintext: u64, named: CheckpointCipher) -> u64 {
    plaintext
        .saturating_add(byte_count(cipher(named).overhead()))
        .saturating_add(FORM_BYTES)
}

/// An object's stored length, when it is one its cipher can have produced
/// from its registered chunk, compressed or not.
///
/// # Errors
/// The length is absent, or no form of the chunk sealed under the object's
/// cipher has it.
pub fn stored_length(object: &CheckpointObject) -> Result<u64> {
    let smallest = stored_ceiling(1, object.cipher);
    let largest = stored_ceiling(object.plaintext.size, object.cipher).min(MAX_OBJECT_BYTES);
    object
        .ciphertext_length
        .filter(|length| (smallest..=largest).contains(length))
        .ok_or_else(|| refused("checkpoint ciphertext length is invalid"))
}

/// Seals `plaintext` for the bucket, once it is the plaintext `object`
/// registered: compressed when that shrinks it, then sealed, then followed by
/// the byte naming its form.
///
/// # Errors
/// The plaintext is not the one registered, the key or nonce is absent or
/// malformed, or the cipher refused.
pub fn seal(
    workspace: &Uuid7,
    object: &mut CheckpointObject,
    plaintext: Zeroizing<Vec<u8>>,
) -> Result<Vec<u8>> {
    // Take the key out up front so an early validation refusal never leaves it on `object`.
    let raw_key = object.data_key.take().map(Zeroizing::new);
    if byte_count(plaintext.len()) != object.plaintext.size
        || !af_crypto::constant_time::eq(
            af_core::etag::sha256_hex(&plaintext).as_bytes(),
            object.plaintext.sha256.as_bytes(),
        )
    {
        return Err(refused(
            "checkpoint plaintext differs from native registration",
        ));
    }
    let id = Uuid7::parse(&object.object_id)?;
    let (key, nonce) = material(raw_key, object.nonce.as_deref())?;
    let (form, body) = form::compress(plaintext);
    let scope = scope(workspace, &object.repository, &id, form);
    let mut stored = cipher(object.cipher).seal(&key, &nonce, &scope.binding(), body)?;
    stored.push(form.byte());
    Ok(stored)
}

/// The plaintext of a stored object, once it is the object registered.
///
/// Its ciphertext digest and length, its tag over its stored form, and its
/// plaintext digest and size must all match: a restore writes nothing one
/// check let through alone.
///
/// # Errors
/// Any one of those checks fails, the stored form is unknown or does not
/// decode, or the key or nonce is absent or malformed.
pub fn open(
    workspace: &Uuid7,
    object: &mut CheckpointObject,
    mut ciphertext: Vec<u8>,
) -> Result<SecretBytes> {
    // Take the key out up front so an early validation refusal never leaves it on `object`.
    let raw_key = object.data_key.take().map(Zeroizing::new);
    let actual_sha256 = af_core::etag::sha256_hex(&ciphertext);
    if object.ciphertext_length != Some(byte_count(ciphertext.len()))
        || byte_count(ciphertext.len()) > MAX_OBJECT_BYTES
        || !object.ciphertext_sha256.as_deref().is_some_and(|expected| {
            af_crypto::constant_time::eq(expected.as_bytes(), actual_sha256.as_bytes())
        })
    {
        return Err(refused(
            "checkpoint ciphertext differs from native registration",
        ));
    }
    let size = usize::try_from(object.plaintext.size)
        .ok()
        .filter(|size| byte_count(*size) <= CHECKPOINT_OBJECT_BYTES)
        .ok_or_else(|| refused("checkpoint plaintext size exceeds a chunk"))?;
    let form = Form::of(
        ciphertext
            .pop()
            .ok_or_else(|| refused("checkpoint stored form is absent"))?,
    )?;
    let id = Uuid7::parse(&object.object_id)?;
    let (key, nonce) = material(raw_key, object.nonce.as_deref())?;
    let scope = scope(workspace, &object.repository, &id, form);
    let opened = cipher(object.cipher).open(&key, &nonce, &scope.binding(), ciphertext)?;
    let plaintext = form::decompress(form, opened, size)?;
    if byte_count(plaintext.expose().len()) != object.plaintext.size
        || !af_crypto::constant_time::eq(
            af_core::etag::sha256_hex(plaintext.expose()).as_bytes(),
            object.plaintext.sha256.as_bytes(),
        )
    {
        return Err(refused("checkpoint plaintext authentication mismatch"));
    }
    Ok(plaintext)
}

/// What an object is bound to: a sealed chunk opens only as the object of the
/// repository and workspace it was sealed for, in the form it was sealed in.
const fn scope<'a>(
    workspace: &'a Uuid7,
    repository: &'a str,
    object: &'a Uuid7,
    form: Form,
) -> CheckpointScope<'a> {
    CheckpointScope {
        workspace_id: workspace,
        repository,
        object_id: object,
        format_version: FORMAT_VERSION,
        compression: form.label(),
    }
}

/// The key and nonce the daemon handed over, the key taken out of `object`.
fn material(
    raw_key: Option<Zeroizing<String>>,
    raw_nonce: Option<&str>,
) -> Result<(SecretBytes, [u8; af_crypto::NONCE_LEN])> {
    let key = raw_key.ok_or_else(|| refused("checkpoint key is absent"))?;
    let key = SecretBytes::new(
        base64::prelude::BASE64_STANDARD
            .decode(key.as_bytes())
            .map_err(|source| encoding("checkpoint key encoding is invalid", source))?,
    );
    let nonce = base64::prelude::BASE64_STANDARD
        .decode(raw_nonce.ok_or_else(|| refused("checkpoint nonce is absent"))?)
        .map_err(|source| encoding("checkpoint nonce encoding is invalid", source))?;
    let nonce = nonce
        .as_slice()
        .try_into()
        .map_err(|_wrong| refused("checkpoint nonce length is invalid"))?;
    Ok((key, nonce))
}

/// A length in memory as the `u64` the wire counts bytes in.
fn byte_count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
mod tests;
