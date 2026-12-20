//! Byte equality whose time does not depend on where two values first differ.
//!
//! RULE CTM in `.orly/standards/domains/auth.md`: a byte-by-byte `==` over a
//! secret, or over a digest that stands in for one, returns at the first
//! difference, and how long it took leaks how much of a guess was right.

use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::digest::{SHA256, digest};

/// Whether `a` and `b` hold the same bytes.
///
/// Two values of different lengths answer `false` at once: a length is
/// public, and what must not leak is how many bytes of the content matched.
/// Values of one length are compared by `CRYPTO_memcmp`, in time independent of
/// where they differ.
#[must_use]
pub fn eq(a: &[u8], b: &[u8]) -> bool {
    verify_slices_are_equal(a, b).is_ok()
}

/// Whether two variable-length secrets hold the same bytes, hiding whether
/// their lengths match.
///
/// Both inputs are reduced to fixed 32-byte SHA-256 digests and compared with
/// `CRYPTO_memcmp`, so differing lengths never short-circuit before the
/// comparison. Use this for shared tokens whose length is itself secret.
#[must_use]
pub fn eq_secret(a: &[u8], b: &[u8]) -> bool {
    let left = digest(&SHA256, a);
    let right = digest(&SHA256, b);
    verify_slices_are_equal(left.as_ref(), right.as_ref()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::{eq, eq_secret};

    #[test]
    fn eq_secret_matches_identical_and_rejects_different_lengths_or_bytes() {
        assert!(eq_secret(b"shared-secret-value", b"shared-secret-value"));
        assert!(!eq_secret(b"shared-secret-value", b"shared-secret-valux"));
        assert!(!eq_secret(b"short", b"much-longer-secret"));
        assert!(eq(b"same", b"same"));
    }
}
