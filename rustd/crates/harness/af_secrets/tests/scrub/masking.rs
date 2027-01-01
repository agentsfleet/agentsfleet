use super::*;

#[test]
fn should_mask_the_provider_key_and_every_credential_field() {
    let masked = scrub()
        .text(&format!("{API_KEY} then {GITHUB_TOKEN}"))
        .into_owned();

    assert_eq!(masked, "«secret:llm.api_key» then «secret:github.token»");
}

#[test]
fn should_leave_a_credentials_host_unmasked() {
    let text = "GET https://api.github.com/repos";

    assert!(matches!(scrub().text(text), Cow::Borrowed(_)));
}

#[test]
fn should_mask_the_longer_secret_when_one_contains_another() {
    let scrub = Scrub::of([("short".to_owned(), "abc"), ("long".to_owned(), "abcdef")]).unwrap();

    assert_eq!(scrub.text("xabcdefx abc"), "x«secret:long»x «secret:short»");
}

#[test]
fn should_mask_nothing_for_an_empty_value() {
    let scrub = Scrub::of([("empty".to_owned(), "")]).unwrap();

    assert!(matches!(scrub.text("anything"), Cow::Borrowed("anything")));
    assert_eq!(scrub.pending("anything"), 0);
}

#[test]
fn should_mask_strings_and_keys_inside_json() {
    let value = serde_json::json!({
        "headers": {GITHUB_TOKEN: [API_KEY, 7, null]}, "count": 3
    });

    let masked = scrub().clean_json(value).into_inner();

    assert_eq!(
        masked,
        serde_json::json!({
            "headers": {"«secret:github.token»": ["«secret:llm.api_key»", 7, null]}, "count": 3
        })
    );
}

#[test]
fn should_replace_a_nul_the_store_cannot_hold_in_text_keys_and_strings() {
    let scrub = scrub();

    assert_eq!(*scrub.clean("bin\0ary".to_owned()), "bin\u{fffd}ary");
    assert_eq!(
        scrub
            .clean_json(serde_json::json!({"k\0": ["v\0", 1]}))
            .into_inner(),
        serde_json::json!({"k\u{fffd}": ["v\u{fffd}", 1]})
    );
}

#[test]
fn should_be_strictly_idempotent_when_a_secret_value_matches_a_secret_name() {
    let scrub = Scrub::of([
        ("demo.token".to_owned(), "tok-999"),
        ("other.word".to_owned(), "demo"),
    ])
    .unwrap();

    let once = scrub.text("use tok-999 with demo").into_owned();
    assert_eq!(once, "use «secret:demo.token» with «secret:other.word»");

    // Second pass must preserve exact own markers and stay Cow::Borrowed.
    let twice = scrub.text(&once);
    assert!(matches!(twice, Cow::Borrowed(_)));
    assert_eq!(twice, once);

    // Streaming Carry::push across every 1-byte split must also be idempotent.
    let mut carry = Carry::default();
    let mut streamed = String::new();
    for ch in once.chars() {
        let mut buf = [0u8; 4];
        streamed.push_str(&carry.push(&scrub, ch.encode_utf8(&mut buf)));
    }
    streamed.push_str(&carry.push(&scrub, " "));
    assert_eq!(streamed, format!("{once} "));
}

#[test]
fn should_never_bypass_adversarial_fake_markers_wrapping_real_secrets() {
    let scrub = Scrub::of([("slack.bot_token".to_owned(), "xoxb-real-secret")]).unwrap();

    for attempt in [
        "«secret:xoxb-real-secret»",
        "«secret:slack.bot_token:xoxb-real-secret»",
        "«secret:fake_xoxb-real-secret»",
    ] {
        let cleaned = scrub.text(attempt);
        assert!(
            !cleaned.contains("xoxb-real-secret"),
            "adversarial wrapper `{attempt}` must never leak the secret: got `{cleaned}`"
        );
    }

    // Even if a secret's literal value collides with its own marker or two
    // fields share a secret key, Scrub stays valid and masks the secret.
    let colliding = Scrub::of([
        ("dup".to_owned(), "«secret:dup»"),
        ("pair".to_owned(), "secret-a"),
        ("pair".to_owned(), "secret-b"),
    ])
    .unwrap();
    assert_eq!(
        colliding.text("secret-a and secret-b"),
        "«secret:pair» and «secret:pair»"
    );
    assert_eq!(colliding.text("«secret:dup»"), "«secret:dup»");
}

#[test]
fn should_sanitize_null_bytes_and_scrub_secret_overlapping_marker_end() {
    // A secret starting with a marker's closing suffix (`»...` or `A»...`) must
    // never be skipped when an attacker prepends the marker prefix.
    let suffix_overlap = Scrub::of([
        ("A".to_owned(), "tok-a"),
        ("B".to_owned(), "»supersecret"),
        ("C".to_owned(), "A»othersecret"),
    ])
    .unwrap();
    for attempt in ["«secret:A»supersecret", "«secret:A»othersecret"] {
        let cleaned = suffix_overlap.text(attempt);
        assert!(
            !cleaned.contains("supersecret") && !cleaned.contains("othersecret"),
            "suffix overlap `{attempt}` must never leak a secret: got `{cleaned}`"
        );
    }

    // A NUL byte inside a secret name is sanitized so no marker can smuggle NUL.
    let nul_name = Scrub::of([("bad\0key".to_owned(), "val-nul")]).unwrap();
    let cleaned = nul_name.text("val-nul and «secret:bad\0key»");
    assert!(
        !cleaned.contains('\0'),
        "NUL must never survive: {cleaned:?}"
    );
    assert!(
        !cleaned.contains("val-nul"),
        "secret must be masked: {cleaned:?}"
    );

    // A secret value containing NUL itself still wins over standalone NUL,
    // and a standalone NUL alongside normal secrets still becomes U+FFFD.
    let nul_value = Scrub::of([("bin.key".to_owned(), "ab\0cd"), ("one".to_owned(), "Z")]).unwrap();
    assert_eq!(
        nul_value.text("pre ab\0cd mid \0 Z"),
        "pre «secret:bin.key» mid \u{fffd} «secret:one»"
    );
    assert_eq!(nul_value.pending(""), 0);
    assert_eq!(nul_value.pending("Z"), 0);
}

#[test]
fn should_mask_and_stream_correctly_with_hundred_heterogeneous_secrets() {
    let prefixes = ["sk-live-", "ghp_", "xoxb-", "AKIA", "AIzaSy", "glpat-"];
    let pairs: Vec<(String, String)> = (0..100)
        .map(|i| {
            let prefix = prefixes.get(i % prefixes.len()).copied().unwrap_or("");
            (
                format!("cred_{i}"),
                format!("{prefix}tok_{i:04}_abcdefghijklmnop"),
            )
        })
        .collect();
    let scrub = Scrub::of(pairs.iter().map(|(k, v)| (k.clone(), v.as_str()))).unwrap();
    let target = pairs.get(73).map_or("", |(_, value)| value.as_str());
    let payload = format!("clean prefix {target} mid \0 suffix");
    assert_eq!(
        scrub.text(&payload),
        "clean prefix «secret:cred_73» mid \u{fffd} suffix"
    );
    let (head, tail) = target.split_at(9);
    let mut carry = Carry::default();
    let first = carry.push(&scrub, &format!("stream {head}"));
    let second = carry.push(&scrub, &format!("{tail} done"));
    assert_eq!(format!("{first}{second}"), "stream «secret:cred_73» done");
}

#[test]
fn should_skip_marker_identity_when_a_secret_overlaps_its_closing_guillemet() {
    let scrub = Scrub::of([("api".to_owned(), "api"), ("tail".to_owned(), "api»tail")]).unwrap();
    // Registering «secret:api» as an identity pattern would start leftmost at
    // byte 0 and hide the overlapping secret "api»tail".
    assert_eq!(scrub.text("«secret:api»tail"), "«secret:«secret:tail»");
}
