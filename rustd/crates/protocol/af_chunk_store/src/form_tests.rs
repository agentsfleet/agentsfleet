//! A chunk restores byte for byte in either stored form, and the byte naming
//! the form is bound by the tag.

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointObject, CheckpointObjectStatus, CheckpointPlaintext,
};
use base64::Engine as _;
use zeroize::Zeroizing;

use super::Form;
use crate::{open, seal, stored_ceiling, stored_length};

type Checked<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const ID: &str = "019f0000-0000-7000-8000-000000000001";
const NONCE: [u8; af_crypto::NONCE_LEN] = [4; af_crypto::NONCE_LEN];
const KEY: [u8; af_crypto::KEY_LEN] = [7; af_crypto::KEY_LEN];

/// Source text, the kind of chunk a workspace is mostly made of.
fn compressible() -> Vec<u8> {
    b"fn main() { println!(\"a workspace file\"); }\n".repeat(4096)
}

/// Bytes no compressor shrinks: a xorshift stream.
fn incompressible() -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    (0..64 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

/// The daemon's registration of `chunk`, before its upload.
fn object(chunk: &[u8]) -> CheckpointObject {
    CheckpointObject {
        object_id: ID.to_owned(),
        repository: "owner/repository".to_owned(),
        plaintext: CheckpointPlaintext {
            sha256: af_core::etag::sha256_hex(chunk),
            size: chunk.len() as u64,
            kind: "file".to_owned(),
        },
        status: CheckpointObjectStatus::Missing,
        cipher: CheckpointCipher::Aes256Gcm,
        nonce: Some(base64::prelude::BASE64_STANDARD.encode(NONCE)),
        data_key: Some(base64::prelude::BASE64_STANDARD.encode(KEY)),
        ciphertext_sha256: None,
        ciphertext_length: None,
        transfer: None,
    }
}

/// `chunk`'s registration once `stored` was uploaded for it.
fn registered(chunk: &[u8], stored: &[u8]) -> CheckpointObject {
    let mut object = object(chunk);
    object.ciphertext_sha256 = Some(af_core::etag::sha256_hex(stored));
    object.ciphertext_length = Some(stored.len() as u64);
    object
}

/// `chunk` sealed for the bucket.
fn sealed(workspace: &Uuid7, chunk: &[u8]) -> Checked<Vec<u8>> {
    Ok(seal(
        workspace,
        &mut object(chunk),
        Zeroizing::new(chunk.to_vec()),
    )?)
}

/// Source text stores as a fifth of itself and opens as the chunk sealed;
/// bytes that do not compress store as they are, at the ceiling a save is
/// charged, and open as well.
#[test]
fn a_compressed_chunk_restores_byte_for_byte() -> Checked {
    let workspace = Uuid7::parse(ID)?;
    let (text, noise) = (compressible(), incompressible());

    let compressed = sealed(&workspace, &text)?;
    let uncompressed = sealed(&workspace, &noise)?;

    assert_eq!(compressed.last(), Some(&Form::Lz4.byte()));
    assert!(compressed.len() * 5 < text.len(), "{}", compressed.len());
    let length = stored_length(&registered(&text, &compressed))?;
    assert_eq!(length, compressed.len() as u64);
    let opened = open(
        &workspace,
        &mut registered(&text, &compressed),
        compressed.clone(),
    )?;
    assert_eq!(opened.expose(), text.as_slice());

    assert_eq!(uncompressed.last(), Some(&Form::Uncompressed.byte()));
    let ceiling = stored_ceiling(noise.len() as u64, CheckpointCipher::Aes256Gcm);
    assert_eq!(uncompressed.len() as u64, ceiling);
    let opened = open(
        &workspace,
        &mut registered(&noise, &uncompressed),
        uncompressed.clone(),
    )?;
    assert_eq!(opened.expose(), noise.as_slice());
    Ok(())
}

/// The form's byte flipped either way, its registration redescribed so the
/// transport digest passes, fails the tag: the cipher bound the form.
#[test]
fn a_flipped_compression_flag_fails_the_tag_check() -> Checked {
    let workspace = Uuid7::parse(ID)?;
    for (chunk, flipped) in [
        (compressible(), Form::Uncompressed),
        (incompressible(), Form::Lz4),
    ] {
        let mut stored = sealed(&workspace, &chunk)?;
        let flag = stored.last_mut().ok_or("a stored chunk is never empty")?;
        *flag = flipped.byte();

        let failure = open(&workspace, &mut registered(&chunk, &stored), stored)
            .err()
            .ok_or("a flipped form opened")?;

        let cause = std::error::Error::source(&failure)
            .and_then(|cause| cause.downcast_ref::<af_crypto::error::Error>())
            .ok_or("the failure is not the cipher's")?;
        assert!(cause.is_open_failed(), "{cause}");
        assert_eq!(
            failure.code(),
            af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
        );
    }
    Ok(())
}

/// A byte that names no form, or a stored object with no byte at all, is
/// refused before the cipher is asked.
#[test]
fn an_unknown_or_absent_form_is_refused() -> Checked {
    let workspace = Uuid7::parse(ID)?;
    let text = compressible();
    let mut stored = sealed(&workspace, &text)?;
    let flag = stored.last_mut().ok_or("a stored chunk is never empty")?;
    *flag = 0xff;

    let failure = open(&workspace, &mut registered(&text, &stored), stored)
        .err()
        .ok_or("an unknown form opened")?;
    let empty = open(&workspace, &mut registered(&text, &[]), Vec::new())
        .err()
        .ok_or("an empty object opened")?;

    assert!(
        failure.to_string().contains("stored form is unknown"),
        "{failure}"
    );
    assert_eq!(
        empty.code(),
        af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
    );
    Ok(())
}

/// A block that decodes to fewer bytes than the registration's size, or to more
/// than it, never reaches the plaintext check: the size bounds what is
/// allocated and what is written.
#[test]
fn a_block_unlike_its_registered_size_is_refused() -> Checked {
    let text = compressible();
    let block = || SecretBytes::new(lz4_flex::block::compress(&text));

    let short = super::decompress(Form::Lz4, block(), text.len() + 1)
        .err()
        .ok_or("a block short of its size decompressed")?;
    let long = super::decompress(Form::Lz4, block(), text.len() - 1)
        .err()
        .ok_or("a block past its size decompressed")?;
    let exact = super::decompress(Form::Lz4, block(), text.len())?;

    assert!(short.to_string().contains("short of its size"), "{short}");
    assert_eq!(
        long.code(),
        af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
    );
    assert!(
        std::error::Error::source(&long)
            .is_some_and(<dyn std::error::Error>::is::<lz4_flex::block::DecompressError>),
        "{long}"
    );
    assert_eq!(exact.expose(), text.as_slice());
    Ok(())
}
