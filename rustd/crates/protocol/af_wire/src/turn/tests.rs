use super::{TurnKind, has_uploads, uploads_of};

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

#[test]
fn every_event_type_round_trips_between_storage_and_wire_spellings() {
    for (value, stored) in [
        (TurnKind::Chat, "chat"),
        (TurnKind::Webhook, "webhook"),
        (TurnKind::Cron, "cron"),
        (TurnKind::Continuation, "continuation"),
    ] {
        assert_eq!(value.as_str(), stored);
        assert_eq!(TurnKind::parse(stored), Some(value));
        let encoded = serde_json::to_value(value);
        assert_eq!(
            encoded.as_ref().ok().and_then(serde_json::Value::as_str),
            Some(stored)
        );
    }
    assert_eq!(TurnKind::parse("future_event"), None);
}
