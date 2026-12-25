use crate::tools::outbound::{RESPONSE_MAX_BYTES, Response};

#[test]
fn should_omit_a_truncated_body_without_hiding_its_incomplete_status() {
    let body = "x".repeat(RESPONSE_MAX_BYTES);
    let response = Response {
        status: 200,
        body: body.clone(),
        truncated: true,
        content_type: Some("text/plain".to_owned()),
        ..Response::default()
    };

    let output = super::render(&response);

    assert!(output.starts_with("Status: 200\nContent-Type: text/plain\n"));
    assert!(output.contains(&format!(
        "[Response truncated at {RESPONSE_MAX_BYTES} bytes]"
    )));
    assert!(output.contains("Incomplete response body omitted"));
    assert!(!output.contains(&body));
    assert!(output.len() < 1024);
}

// Value: protects=one large reply does not fill the model's window; fails_when=
// a body the hook read whole is handed over past the longest one shown, or one
// that fits is withheld; seam=what the model reads back.
#[test]
fn should_hand_over_a_complete_body_only_up_to_the_longest_shown() {
    for (longer, shown) in [(0, true), (1, false)] {
        let body = "x".repeat(super::SHOWN_MAX_BYTES + longer);
        let response = Response {
            status: 200,
            body: body.clone(),
            ..Response::default()
        };

        let output = super::render(&response);

        assert_eq!(output.contains(&body), shown, "{longer}");
        assert_eq!(output.contains(super::LONG_BODY), !shown, "{longer}");
        assert!(!output.contains("truncated"), "{longer}");
    }
}
