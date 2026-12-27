//! The error type's own surface: every accessor, code, rendering and source.
//!
//! These paths are the ones a human reads at three in the morning, and they are
//! the easiest to leave untested because the happy path never touches them. A
//! `Display` that panics, or a `source()` that returns the wrong link, only
//! shows up while something else is already going wrong.
#![cfg(feature = "test-util")]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::error::Error as _;

use af_crypto::aad::Aad;
use af_crypto::envelope::Sealer;
use af_crypto::mac::HmacSha256Tag;
use af_crypto::secret::{Dek, Kek};

const KEK_HEX: &str = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";

fn kek() -> Kek {
    Kek::from_hex(KEK_HEX).unwrap()
}

/// One error of each kind, so every accessor is exercised against every kind.
fn one_of_each() -> Vec<(&'static str, af_crypto::error::Error)> {
    let aad = Aad::new("ws_1", "k");
    let envelope = Sealer::new().seal(&kek(), &aad, b"payload").unwrap();

    let (sealer, entropy) = Sealer::new_mocked();
    entropy.fail_next();

    vec![
        ("key hex", Kek::from_hex("nope").expect_err("short hex")),
        (
            "malformed envelope",
            Dek::from_slice(&[0_u8; 3]).expect_err("3 bytes is not a key"),
        ),
        (
            "open failed",
            envelope
                .open(&kek(), &Aad::new("ws_9", "k"))
                .expect_err("foreign associated data"),
        ),
        (
            "mac mismatch",
            HmacSha256Tag::compute(&kek(), b"a")
                .verify(&HmacSha256Tag::compute(&kek(), b"b"))
                .expect_err("different messages"),
        ),
        (
            "signature mismatch",
            af_crypto::signature::verify_ecdsa_p256_sha256(b"not a key", b"m", b"not a signature")
                .expect_err("no key, no signature"),
        ),
        (
            "entropy",
            sealer.seal(&kek(), &aad, b"x").expect_err("dead entropy"),
        ),
    ]
}

/// Exactly one accessor answers true for each error — no overlap, no gaps.
#[test]
fn test_every_error_answers_exactly_one_accessor() {
    for (label, error) in one_of_each() {
        let answers = [
            error.is_key_hex(),
            error.is_malformed_envelope(),
            error.is_open_failed(),
            error.is_mac_mismatch(),
            error.is_signature_mismatch(),
            error.is_entropy(),
        ];
        assert_eq!(
            answers.iter().filter(|answer| **answer).count(),
            1,
            "{label}: expected exactly one accessor to answer true, got {answers:?}"
        );
    }
}

/// Each kind maps to its registry code: a malformed envelope to `UZ-VAULT-001`,
/// every other failure to `UZ-INTERNAL-003`.
#[test]
fn test_error_codes_match_the_registry() {
    for (label, error) in one_of_each() {
        let expected = if error.is_malformed_envelope() {
            "UZ-VAULT-001"
        } else {
            "UZ-INTERNAL-003"
        };
        assert_eq!(error.code().as_str(), expected, "{label} mapped wrongly");
    }
}

/// The rendering leads with the code and then says what happened.
#[test]
fn test_error_display_leads_with_the_code() {
    for (label, error) in one_of_each() {
        let rendered = error.to_string();
        assert!(
            rendered.starts_with(&format!("[{}]", error.code().as_str())),
            "{label}: expected a leading code, got {rendered}"
        );
        assert!(
            rendered.len() > error.code().as_str().len() + 2,
            "{label}: expected a description after the code, got {rendered}"
        );
    }
}

/// No rendering carries key material, including the one that formats a length.
#[test]
fn test_error_rendering_carries_no_key_material() {
    for (label, error) in one_of_each() {
        let rendered = format!("{error}{error:?}");
        assert!(!rendered.contains(KEK_HEX), "{label} leaked the key");
        assert!(!rendered.contains("payload"), "{label} leaked a plaintext");
    }
}

/// Every error in this crate is a ROOT, and says everything in its own message.
///
/// None of the kinds wrap a foreign error, and one of them declines to on
/// purpose: `EnvelopeOpen` does not carry the AEAD library's reason, because
/// distinguishing "bad tag" from "bad nonce" for a caller is the beginning of a
/// padding oracle. So a chain walker must find nothing beneath these.
///
/// This asserted `is_some()` until the source of every error in the workspace
/// was its own private `ErrorKind` — which made `{:#}` print each message
/// twice and published a `pub(crate)` type through a public trait.
#[test]
fn test_every_error_is_a_root_with_a_complete_message() {
    for (label, error) in one_of_each() {
        assert!(
            error.source().is_none(),
            "{label} reports a cause; nothing in this crate wraps one"
        );
        assert!(
            !error.to_string().is_empty(),
            "{label} must carry its whole explanation itself"
        );
    }
}

/// A well-formed length carrying a character that is not a hex digit.
///
/// The gap this closes: every prior hex test was the WRONG LENGTH, so the
/// digit check had no coverage at all and a decoder that accepted anything of
/// the right size would have passed the suite.
#[test]
fn test_a_bad_digit_at_the_right_length_is_refused() {
    for spoiled in ["zz", "g0", "0 ", "0-", "é\u{301}"] {
        let mut text = KEK_HEX.to_owned();
        text.replace_range(0..spoiled.len().min(2), &spoiled[..spoiled.len().min(2)]);
        let error = Kek::from_hex(&text).expect_err("a non-hex digit must be refused");

        assert!(
            error.is_key_hex(),
            "{spoiled:?} was not reported as key hex"
        );
    }
}
