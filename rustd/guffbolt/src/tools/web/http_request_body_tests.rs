use crate::tools::outbound::{RESPONSE_MAX_BYTES, Response};

fn answered(body: String, truncated: bool) -> String {
    super::render(&Response {
        status: 200,
        body,
        truncated,
        ..Response::default()
    })
}

// Value: protects=a long reply is read in part instead of being hidden, and
// never fills the model's window; fails_when=any length is withheld whole, or
// one past the output budget is handed over uncut; seam=what the model reads.
#[test]
fn a_body_is_shown_whole_up_to_the_output_budget_and_in_part_past_it() {
    let whole = "x".repeat(40_000);
    assert_eq!(
        answered(whole.clone(), false),
        format!("Status: 200\n\nResponse Body:\n{whole}")
    );

    for length in [40_001, 1024 * 1024 + 1, RESPONSE_MAX_BYTES] {
        let half = "x".repeat(20_000);
        assert_eq!(
            answered("x".repeat(length), false),
            format!(
                "Status: 200\n\nResponse Body:\n{half}\n... {} bytes omitted ...\n{half}",
                length - 40_000
            )
        );
    }
}

#[test]
fn a_reply_longer_than_the_hook_reads_says_where_reading_stopped() {
    let output = answered("x".repeat(RESPONSE_MAX_BYTES), true);

    assert!(
        output.starts_with(
            "Status: 200\n[Response truncated at 5242880 bytes]\n\nResponse Body:\nxxxx"
        ),
        "{}",
        output.get(..100).unwrap_or_default()
    );
    assert!(output.contains("\n... 5202880 bytes omitted ...\n"));
}
