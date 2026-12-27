use super::*;

#[tokio::test]
async fn an_earlier_turns_file_is_named_by_its_path_and_sent_as_no_part() {
    let script = Script::new([vec![say("ok")]]).with_inputs(Inputs::TEXT_AND_IMAGE);
    let eng = engine(Vec::new(), &script);
    let png = real_png();
    let mut held = payload(&[], unbounded());
    held.history.push(Turn {
        sequence: 1,
        actor: Cow::Borrowed("steer:person"),
        event_type: Some(TurnKind::Chat),
        message: Cow::Borrowed("first turn"),
        uploads: vec![upload(
            "u-hist",
            Some("old.png"),
            "image/png",
            png.len() as u64,
        )],
        calls: Vec::new(),
        answer: Cow::Borrowed("seen"),
        task: None,
    });
    let prepared = vec![PreparedUpload {
        id: "u-hist".to_owned(),
        placement: UploadPlacement::Placed,
        verified_bytes: Some(Bytes::from(png)),
    }];

    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let history_parts = user_parts(&sent[0].messages[0]);
    assert_eq!(
        history_parts.len(),
        1,
        "earlier turn carries path line alone, never media parts"
    );
    let text = history_parts[0].as_text().unwrap();
    assert!(
        text.contains("/workspace/.agentsfleet/uploads/u-hist/old.png"),
        "{text}"
    );
}

#[tokio::test]
async fn a_provider_that_refuses_the_parts_ends_the_run_with_its_failure() {
    let script =
        Script::failing(Vec::new(), || Error::refused(413)).with_inputs(Inputs::TEXT_AND_IMAGE);
    let eng = engine(Vec::new(), &script);
    let png = real_png();
    let mut held = payload(&[], unbounded());
    held.uploads = vec![upload(
        "u-big",
        Some("big.png"),
        "image/png",
        png.len() as u64,
    )];
    let prepared = vec![PreparedUpload {
        id: "u-big".to_owned(),
        placement: UploadPlacement::Placed,
        verified_bytes: Some(Bytes::from(png)),
    }];

    let out = drive_with(&eng, &held, &prepared).await;
    let ResultOutcome::Failed(failure) = out.result.outcome else {
        panic!("provider 413 must fail the run loudly");
    };
    assert!(failure.detail.contains("413"), "{}", failure.detail);
    assert_eq!(
        script.sent().len(),
        1,
        "must not silently retry without media parts"
    );
}
