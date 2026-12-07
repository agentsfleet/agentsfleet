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

    let output = super::render(&response, RESPONSE_MAX_BYTES);

    assert!(output.starts_with("Status: 200\nContent-Type: text/plain\n"));
    assert!(output.contains(&format!(
        "[Response truncated at {RESPONSE_MAX_BYTES} bytes]"
    )));
    assert!(output.contains("Incomplete response body omitted"));
    assert!(!output.contains(&body));
    assert!(output.len() < 1024);
}
