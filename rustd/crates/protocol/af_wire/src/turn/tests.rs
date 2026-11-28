use super::{MessageImage, TurnKind, images_of};

#[test]
fn a_stored_image_keeps_its_contents_out_of_debug_output() {
    let request =
        r#"{"message":"What colour?","images":[{"media_type":"image/png","data":"aW1hZ2U="}]}"#;
    let images = images_of(request);
    assert_eq!(
        images,
        [MessageImage {
            media_type: "image/png".into(),
            data: "aW1hZ2U=".into()
        }]
    );
    assert_eq!(
        format!("{images:?}"),
        "[MessageImage { encoded_bytes: 8, .. }]"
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
