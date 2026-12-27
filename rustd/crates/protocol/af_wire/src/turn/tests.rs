use super::{has_uploads, uploads_of};

#[test]
fn uploads_of_reads_stored_upload_ids_and_ignores_missing_field() {
    let request = r#"{"message":"","uploads":["019a0000-0000-7000-8000-000000000001"]}"#;
    assert!(has_uploads(request));
    assert_eq!(
        uploads_of(request),
        vec!["019a0000-0000-7000-8000-000000000001".to_owned()]
    );
    assert!(!has_uploads(r#"{"message":"text only"}"#));
    assert_eq!(
        uploads_of(r#"{"message":"text only"}"#),
        Vec::<String>::new()
    );
}
