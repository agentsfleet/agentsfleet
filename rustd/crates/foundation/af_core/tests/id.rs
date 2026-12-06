//! Identity validation: the accept/reject set `af_core::id::Uuid7::parse` enforces.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::{ENTROPY_LEN, Uuid7};
use jiff::Timestamp;

/// The instant `millis` after the epoch, for a fixture.
fn at(millis: i64) -> Timestamp {
    Timestamp::from_millisecond(millis).expect("a fixture instant is in range")
}

/// An arbitrary representable instant, and the millisecond after it.
///
/// Named so the ordering test reads as "one millisecond apart" rather than as
/// two long numerals a reader has to diff by eye (RULE UFS).
const AN_INSTANT_MS: i64 = 1_000_000_000_000;
const ONE_MILLISECOND_LATER_MS: i64 = AN_INSTANT_MS + 1;

/// A canonical version-7 identifier: lowercase hex, dashes at 8/13/18/23,
/// version nibble `7` at offset 14, RFC 4122 variant `8` at offset 19.
const CANONICAL: &str = "0198f3a2-7c1b-7def-8abc-1234567890ab";

#[test]
fn should_accept_a_canonical_lowercase_version_7_identifier() {
    let id = Uuid7::parse(CANONICAL).unwrap();
    assert_eq!(id.as_str(), CANONICAL);
    assert_eq!(id.to_string(), CANONICAL);
}

/// Catches the bug the lowercase rule exists to prevent: one entity reachable under
/// two spellings, because Postgres folds `::uuid` to lowercase while every
/// text-keyed use (dedupe keys, bus subjects, string equality) does not.
#[test]
fn test_uuid_v7_rejects_uppercase() {
    let upper = CANONICAL.to_uppercase();
    // Precondition: the value differs only in case, so nothing else can explain
    // a rejection.
    assert_eq!(upper.to_lowercase(), CANONICAL);

    let err = Uuid7::parse(&upper).unwrap_err();
    assert!(err.is_id_shape(), "expected a shape failure, got {err}");
    assert_eq!(err.code().as_str(), "UZ-UUIDV7-009");
    assert!(
        err.to_string().contains("lowercase hex"),
        "error should name the rule it broke: {err}"
    );
}

/// Rejection, never normalization: a caller must not be able to recover a
/// lowercase value from the uppercase input by round-tripping it.
#[test]
fn should_not_normalize_uppercase_into_a_valid_identifier() {
    for upper in [
        CANONICAL.to_uppercase().as_str(),
        "0198F3A2-7C1B-7DEF-8ABC-1234567890AB",
        // A single uppercase character is enough.
        "0198f3a2-7c1b-7def-8abc-1234567890aB",
    ] {
        let err = Uuid7::parse(upper).unwrap_err();
        assert!(err.is_id_shape(), "{upper}: {err}");
    }
}

#[test]
fn should_reject_lengths_other_than_36() {
    for wrong in ["", "0198f3a2", &CANONICAL[..35], &format!("{CANONICAL}a")] {
        let err = Uuid7::parse(wrong).unwrap_err();
        assert!(err.to_string().contains("36 characters"), "input {wrong:?}");
    }
}

#[test]
fn should_reject_a_dash_out_of_position() {
    // Dash moved from offset 8 to offset 7; length still 36.
    let moved = "0198f3a-27c1b-7def-8abc-1234567890ab";
    assert_eq!(moved.len(), 36);
    let err = Uuid7::parse(moved).unwrap_err();
    assert!(
        err.to_string().contains("dashes at 8, 13, 18 and 23"),
        "{err}"
    );
}

#[test]
fn should_reject_non_hex_characters() {
    // 'g' is outside a-f.
    let err = Uuid7::parse("0198f3a2-7c1b-7def-8abc-1234567890ag").unwrap_err();
    assert!(err.is_id_shape(), "{err}");
    // Unicode that happens to be 36 BYTES must not slip through a length check
    // that counts bytes; it is 22 characters.
    let cjk = "日本語語-7c1b-7def-8abc-12345678";
    assert_eq!(cjk.len(), 36, "precondition: 36 bytes");
    assert_eq!(
        cjk.chars().count(),
        28,
        "precondition: fewer than 36 characters"
    );
    assert!(Uuid7::parse(cjk).unwrap_err().is_id_shape());
}

#[test]
fn should_reject_a_version_nibble_other_than_7() {
    // Version 4 in an otherwise canonical identifier.
    let v4 = "0198f3a2-7c1b-4def-8abc-1234567890ab";
    let err = Uuid7::parse(v4).unwrap_err();
    assert!(err.to_string().contains("version nibble"), "{err}");
}

#[test]
fn should_reject_a_variant_outside_rfc_4122() {
    // Variant nibble must be 8, 9, a or b.
    for variant in ['0', '7', 'c', 'f'] {
        let mut text = String::from(CANONICAL);
        text.replace_range(19..20, &variant.to_string());
        let err = Uuid7::parse(&text).unwrap_err();
        assert!(
            err.to_string().contains("variant nibble"),
            "{variant}: {err}"
        );
    }
    for variant in ['8', '9', 'a', 'b'] {
        let mut text = String::from(CANONICAL);
        text.replace_range(19..20, &variant.to_string());
        Uuid7::parse(&text).unwrap_or_else(|e| unreachable!("variant {variant} is RFC 4122: {e}"));
    }
}

#[test]
fn should_round_trip_through_serde_unchanged() {
    let id = Uuid7::parse(CANONICAL).unwrap();
    let json = serde_json::to_string(&id).unwrap();
    assert_eq!(json, format!("\"{CANONICAL}\""));
    assert_eq!(serde_json::from_str::<Uuid7>(&json).unwrap(), id);
}

/// A JSON producer may escape any character. `Uuid7`'s deserializer reads through
/// `String`, so an escaped-but-canonical identifier is unescaped before it is
/// validated; a borrowing deserializer would reject it and call the rejection an
/// optimization.
#[test]
fn should_accept_an_escaped_but_canonical_identifier() {
    // `-` is '-'; the unescaped text is exactly CANONICAL.
    let escaped = "\"0198f3a2\\u002d7c1b\\u002d7def\\u002d8abc\\u002d1234567890ab\"";
    let id: Uuid7 = serde_json::from_str(escaped).unwrap();
    assert_eq!(id.as_str(), CANONICAL);
}

#[test]
fn should_reject_uppercase_through_serde_too() {
    let json = format!("\"{}\"", CANONICAL.to_uppercase());
    let err = serde_json::from_str::<Uuid7>(&json).unwrap_err();
    assert!(err.to_string().contains("lowercase hex"), "{err}");
}

// ── Minting ─────────────────────────────────────────────────────────────────
//
// `Uuid7::encode` delegates the bit layout to `uuid::Builder`, so these do not
// re-test the crate's shifting. They pin the three behaviours that are OURS:
// the two instants the builder would silently accept and we refuse, and the
// canonical spelling the builder does not enforce.

/// Every minted identifier survives this crate's own parser.
///
/// The property that makes minting safe by construction: `encode` renders and
/// then re-parses, so it cannot emit a value `parse` would refuse. A regression
/// in either half fails here rather than at the first `::uuid` bind.
#[test]
fn should_mint_an_identifier_its_own_parser_accepts() {
    let minted = Uuid7::encode(at(1_724_600_000_000), [0xab; ENTROPY_LEN])
        .expect("a representable instant mints");
    assert_eq!(minted.as_str().len(), af_core::id::TEXT_LEN);
    assert_eq!(
        Uuid7::parse(minted.as_str()).expect("a minted identifier re-parses"),
        minted
    );
}

/// The timestamp is big-endian and leading, so minting order IS sort order.
///
/// This is the whole reason the product uses version 7 rather than version 4,
/// and it is a property of the rendered TEXT — which is what every index,
/// cursor and cache key actually compares.
#[test]
fn should_sort_minted_identifiers_by_the_instant_they_carry() {
    let earlier = Uuid7::encode(at(AN_INSTANT_MS), [0xff; ENTROPY_LEN]).expect("representable");
    let later =
        Uuid7::encode(at(ONE_MILLISECOND_LATER_MS), [0x00; ENTROPY_LEN]).expect("representable");
    // Entropy is deliberately inverted: if the timestamp were not leading and
    // big-endian, the all-`0xff` entropy would sort the EARLIER one last.
    assert!(
        earlier.as_str() < later.as_str(),
        "{} should sort before {}",
        earlier.as_str(),
        later.as_str()
    );
}

/// The last instant a `Timestamp` holds still fits the 48-bit field.
///
/// `uuid::Builder::from_unix_timestamp_millis` MASKS an oversized value into
/// the field, which would mint an identifier that sorts wrongly for the rest
/// of the row's life. `Uuid7::encode` carries no upper-bound check because the
/// field runs to the year 10889 and a `Timestamp` ends at 9999; this pins that.
#[test]
fn should_mint_the_last_instant_a_timestamp_holds() {
    let minted = Uuid7::encode(Timestamp::MAX, [0; ENTROPY_LEN]).expect("year 9999 fits");
    assert_eq!(
        Uuid7::parse(minted.as_str()).expect("a minted identifier re-parses"),
        minted
    );
}

/// A pre-epoch instant is refused rather than wrapped.
///
/// The builder takes a `u64`; a negative instant cast into one becomes a
/// far-future timestamp, which is worse than a failure because nothing
/// downstream can detect it.
#[test]
fn should_refuse_an_instant_before_the_unix_epoch() {
    let err = Uuid7::encode(at(-1), [0; ENTROPY_LEN])
        .expect_err("a pre-epoch instant is unrepresentable");
    assert_eq!(err.code(), af_core::error_code::UUIDV7_INVALID_ID_SHAPE);
}

/// The raw bytes round-trip back through the canonical spelling.
///
/// Both directions matter: a decode that silently answered zeroes would still
/// produce a plausible-looking value everywhere it is used, and only a
/// comparison against the text it came from catches that.
#[test]
fn test_raw_bytes_round_trip_through_the_canonical_spelling() {
    for text in [
        "0197a4ba-8d3a-7f13-8abc-123456789abc",
        "01920000-0000-7000-8000-000000000000",
        "ffffffff-ffff-7fff-bfff-ffffffffffff",
    ] {
        let id = Uuid7::parse(text).expect("the fixture is a v7 spelling");
        let raw = id.to_bytes();

        assert_ne!(
            raw,
            [0u8; af_core::id::BYTE_LEN],
            "{text} decoded to nothing"
        );
        assert_eq!(uuid::Uuid::from_bytes(raw).to_string(), text);
    }
}

/// An identifier given up as text is its canonical spelling, byte for byte:
/// the wire field it lands in reads exactly what `as_str` would have.
#[test]
fn should_give_up_its_canonical_text_when_converted_to_a_string() {
    let text = "0197a4ba-8d3a-7f13-8abc-123456789abc";
    let id = Uuid7::parse(text).expect("the fixture is a v7 spelling");
    let given: String = id.into();
    assert_eq!(given, text);
}

/// An identifier compares equal to its own spelling from either side, so a
/// wire field and a typed id can be checked without a parse.
#[test]
fn should_equal_its_canonical_text_from_either_side() {
    let text = "0197a4ba-8d3a-7f13-8abc-123456789abc";
    let id = Uuid7::parse(text).expect("the fixture is a v7 spelling");
    let owned = text.to_owned();
    assert_eq!(id, *text);
    assert_eq!(*text, id);
    assert_eq!(text, id);
    assert_eq!(id, owned);
    assert_eq!(owned, id);
    assert_ne!(id, *"0197a4ba-8d3a-7f13-8abc-123456789abd");
}

#[test]
fn should_match_str_hash_for_borrow_lookups_and_accept_escaped_json() {
    let text = "0197a4ba-8d3a-7f13-8abc-123456789abc";
    let id = Uuid7::parse(text).expect("the fixture is a v7 spelling");
    let mut map = std::collections::HashMap::new();
    map.insert(id.clone(), 42_u32);
    assert_eq!(map.get(text), Some(&42));
    assert_eq!(
        format!("{id:?}"),
        format!("Uuid7({text:?})"),
        "Debug keeps the canonical tuple form"
    );
    let escaped = format!(r#""\u0030{}""#, &text[1..]);
    let decoded: Uuid7 = serde_json::from_str(&escaped).expect("escaped canonical JSON parses");
    assert_eq!(decoded, id);
    assert_eq!(
        serde_json::to_string(&id).expect("serializes"),
        format!(r#""{text}""#)
    );
}
