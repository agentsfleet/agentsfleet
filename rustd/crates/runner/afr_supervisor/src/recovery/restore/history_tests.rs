//! An upload can reuse storage and a restore can uniquely own plaintext.
use super::history::append_chunk;
use crate::recovery::catalog::Catalog;
use af_crypto::secret::SecretBytes;
use std::sync::Arc;
use zeroize::Zeroizing;

#[test]
fn history_borrows_catalog_bytes_before_registration() -> crate::Result<()> {
    let saved = Zeroizing::new(b"history".to_vec());
    let original = saved.as_ptr();
    let catalog = Catalog::build(
        None,
        saved,
        Vec::new(),
        &tokio_util::sync::CancellationToken::new(),
    )?;
    let mut seen = 0;
    for (_, bytes) in catalog.history() {
        assert_eq!(bytes.as_ptr(), original);
        seen += 1;
    }
    assert_eq!(seen, 1);
    Ok(())
}

#[test]
fn history_reuses_owned_bytes_and_preserves_shared_chunks() {
    let first = Arc::new(SecretBytes::new(b"one".to_vec()));
    let original = first.expose().as_ptr();
    let mut history = Zeroizing::new(Vec::new());
    append_chunk(&mut history, first);
    assert_eq!(history.as_ptr(), original);
    let repeated = Arc::new(SecretBytes::new(b"repeat".to_vec()));
    append_chunk(&mut history, Arc::clone(&repeated));
    append_chunk(&mut history, Arc::clone(&repeated));
    assert_eq!(&**history, b"onerepeatrepeat");

    let mut shared = Zeroizing::new(Vec::new());
    append_chunk(&mut shared, Arc::clone(&repeated));
    assert_eq!(&**shared, b"repeat");
    assert_eq!(repeated.expose(), b"repeat");
}
