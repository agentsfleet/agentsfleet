#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::borrow::Cow;

use af_egress::testing::CountingMint;
use af_providers::Error;
use af_wire::run::{RunPayload, RunUpload, Turn};
use af_wire::turn::TurnKind;
use bytes::Bytes;
use guffbolt::{Inputs, Kind, MediaType, Message, Part};
use tokio_util::sync::CancellationToken;

use super::tests::engine;
use crate::ResultOutcome;
use crate::engine::{AgentEngine, AgentRun, Meter, PreparedUpload, UploadPlacement};
use crate::fixture::{Frames, Script, payload, say, unbounded};
use crate::testing::{Discard, NoInbox};

fn real_png() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 8, image::Rgb([10, 200, 30]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn upload(id: &str, name: Option<&str>, media_type: &str, size_bytes: u64) -> RunUpload {
    RunUpload {
        id: id.to_owned(),
        name: name.map(str::to_owned),
        media_type: media_type.to_owned(),
        size_bytes,
        sha256: "ab".repeat(32),
        url: Some("https://r2.example.test/obj".to_owned()),
    }
}

async fn drive_with(
    engine: &impl AgentEngine,
    held: &RunPayload<'_>,
    uploads: &[PreparedUpload],
) -> crate::RunOutput {
    let frames = Frames::default();
    let sink = frames.sink();
    let stop = CancellationToken::new();
    let agent = afr_guest_client::AgentSlot::unavailable(afr_guest_client::Unavailable::NoSandbox);
    let out = engine
        .run(AgentRun {
            browser: None,
            recovery: None,
            prepared_durable_task: None,
            recovered_durable_task: None,
            recovered_turn: None,
            run: held,
            uploads,
            memory: afr_memory::Seed::default(),
            agent: &agent,
            mint: &CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox: &NoInbox,
            events: &sink,
            meter: &Meter::default(),
            stop: &stop,
        })
        .await
        .unwrap();
    let _ = frames.taken();
    out
}

fn placed(id: &str, data: &[u8]) -> PreparedUpload {
    PreparedUpload {
        id: id.to_owned(),
        placement: UploadPlacement::Placed,
        verified_bytes: Some(Bytes::copy_from_slice(data)),
    }
}

fn user_parts(message: &Message) -> &[Part] {
    match message {
        Message::User { parts } => parts,
        other => panic!("expected user message, got {other:?}"),
    }
}

#[tokio::test]
async fn a_pdf_the_model_does_not_list_is_named_by_its_path_alone() {
    let script = Script::new([vec![say("ok")]]).with_inputs(Inputs::TEXT_AND_IMAGE);
    let eng = engine(Vec::new(), &script);
    let mut held = payload(&[], unbounded());
    held.uploads = vec![upload("u-pdf", Some("q3.pdf"), "application/pdf", 128)];
    let prepared = vec![PreparedUpload {
        id: "u-pdf".to_owned(),
        placement: UploadPlacement::Placed,
        verified_bytes: Some(Bytes::from_static(b"%PDF-1.7")),
    }];

    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let parts = user_parts(&sent[0].messages[0]);
    assert_eq!(
        parts.len(),
        1,
        "unlisted PDF sends path line alone, no media part"
    );
    let text = parts[0].as_text().unwrap();
    assert!(
        text.contains("/workspace/.agentsfleet/uploads/u-pdf/q3.pdf"),
        "{text}"
    );
}

#[tokio::test]
async fn a_pdf_the_model_lists_is_sent_and_named() {
    let inputs = Inputs::TEXT_AND_IMAGE.with(Kind::Pdf);
    let script = Script::new([vec![say("ok")]]).with_inputs(inputs);
    let eng = engine(Vec::new(), &script);
    let mut held = payload(&[], unbounded());
    held.uploads = vec![
        upload("u-pdf", Some("q3.pdf"), "application/pdf", 8),
        upload("u-anon", None, "application/pdf", 8),
        upload("u-bin", None, "application/octet-stream", 4),
    ];
    let prepared = vec![
        placed("u-pdf", b"%PDF-1.7"),
        placed("u-anon", b"%PDF-1.7"),
        placed("u-bin", b"\0\x01\x02\x03"),
    ];
    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let parts = user_parts(&sent[0].messages[0]);
    assert_eq!(parts.len(), 3);
    assert!(
        parts[0]
            .as_text()
            .unwrap()
            .contains("/workspace/.agentsfleet/uploads/u-pdf/q3.pdf")
    );
    match &parts[1] {
        Part::Media(media) => {
            assert_eq!(media.media_type, MediaType::Pdf);
            assert_eq!(media.name.as_deref(), Some("q3.pdf"));
        }
        other @ Part::Text(_) => panic!("expected PDF media part, got {other:?}"),
    }
    assert!(
        matches!(&parts[2], Part::Media(m) if m.media_type == MediaType::Pdf && m.name.is_none())
    );
}

#[tokio::test]
async fn a_file_that_cannot_be_fetched_is_said_so_in_its_line_and_the_run_goes_on() {
    let script = Script::new([vec![say("ok")]]).with_inputs(Inputs::TEXT_AND_IMAGE);
    let eng = engine(Vec::new(), &script);
    let mut held = payload(&[], unbounded());
    held.event.request_json = Cow::Borrowed(r#"{"message":""}"#);
    held.uploads = vec![
        upload("u-403", Some("secret.png"), "image/png", 10),
        upload("u-missing", Some("nolink.pdf"), "application/pdf", 10),
    ];
    let prepared = vec![PreparedUpload {
        id: "u-403".to_owned(),
        placement: UploadPlacement::Unplaced {
            reason: "download refused (403)".to_owned(),
        },
        verified_bytes: None,
    }];

    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let parts = user_parts(&sent[0].messages[0]);
    assert_eq!(parts.len(), 1, "unfetched files attach zero media parts");
    let text = parts[0].as_text().unwrap();
    assert!(
        text.contains("[file secret.png: could not be placed: download refused (403)]"),
        "{text}"
    );
    assert!(
        text.contains("[file nolink.pdf: could not be placed: upload unavailable]"),
        "{text}"
    );
}

#[tokio::test]
async fn a_fetched_file_that_fails_its_digest_is_neither_placed_nor_sent() {
    let script = Script::new([vec![say("ok")]]).with_inputs(Inputs::TEXT_AND_IMAGE);
    let eng = engine(Vec::new(), &script);
    let mut held = payload(&[], unbounded());
    held.uploads = vec![
        upload("u-bad-digest", Some("tampered.png"), "image/png", 10),
        upload("u-corrupt-img", Some("corrupt.png"), "image/png", 4),
    ];
    let prepared = vec![
        PreparedUpload {
            id: "u-bad-digest".to_owned(),
            placement: UploadPlacement::Unplaced {
                reason: "digest mismatch".to_owned(),
            },
            verified_bytes: None,
        },
        PreparedUpload {
            id: "u-corrupt-img".to_owned(),
            placement: UploadPlacement::Placed,
            verified_bytes: Some(Bytes::from_static(b"not-a-png")),
        },
    ];

    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let parts = user_parts(&sent[0].messages[0]);
    assert_eq!(
        parts.len(),
        1,
        "tampered digest and refused image send no media parts"
    );
    let text = parts[0].as_text().unwrap();
    assert!(
        text.contains("[file tampered.png: could not be placed: digest mismatch]"),
        "{text}"
    );
    assert!(
        text.contains("/workspace/.agentsfleet/uploads/u-corrupt-img/corrupt.png"),
        "{text}"
    );
    assert!(
        text.contains("attached image corrupt.png could not be inlined"),
        "failed image inline must leave a clear prompt note instead of silent drop: {text}"
    );
}

#[tokio::test]
async fn an_oversized_non_image_media_upload_is_not_inlined_and_notes_its_path() {
    let inputs = Inputs::TEXT_AND_IMAGE.with(Kind::Pdf);
    let script = Script::new([vec![say("ok")]]).with_inputs(inputs);
    let eng = engine(Vec::new(), &script);
    let raw_len = (af_wire::protocol::MESSAGE_BYTES_MAX / 4) * 3 + 3;
    let mut held = payload(&[], unbounded());
    held.uploads = vec![upload(
        "u-huge-pdf",
        Some("manual.pdf"),
        "application/pdf",
        raw_len as u64,
    )];
    let prepared = vec![PreparedUpload {
        id: "u-huge-pdf".to_owned(),
        placement: UploadPlacement::Placed,
        verified_bytes: Some(Bytes::from(vec![b'a'; raw_len])),
    }];

    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let parts = user_parts(&sent[0].messages[0]);
    assert_eq!(
        parts.len(),
        1,
        "oversized PDF must not be inlined on the wire"
    );
    let text = parts[0].as_text().unwrap();
    assert!(
        text.contains("/workspace/.agentsfleet/uploads/u-huge-pdf/manual.pdf"),
        "{text}"
    );
    assert!(
        text.contains("attached file manual.pdf exceeds the inline wire size limit"),
        "{text}"
    );
}

#[tokio::test]
async fn a_file_the_sandbox_cannot_hold_is_said_so_and_the_run_goes_on() {
    let script = Script::new([vec![say("ok")]]).with_inputs(Inputs::TEXT_AND_IMAGE);
    let eng = engine(Vec::new(), &script);
    let png = real_png();
    let mut held = payload(&[], unbounded());
    held.uploads = vec![upload(
        "u-full",
        Some("shot.png"),
        "image/png",
        png.len() as u64,
    )];
    let prepared = vec![PreparedUpload {
        id: "u-full".to_owned(),
        placement: UploadPlacement::Unplaced {
            reason: "sandbox write failed".to_owned(),
        },
        verified_bytes: Some(Bytes::from(png)),
    }];

    let out = drive_with(&eng, &held, &prepared).await;
    assert!(matches!(out.result.outcome, ResultOutcome::Completed(_)));
    let sent = script.sent();
    let parts = user_parts(&sent[0].messages[0]);
    assert_eq!(
        parts.len(),
        2,
        "verified current-turn PNG still reaches image model"
    );
    assert!(
        parts[0]
            .as_text()
            .unwrap()
            .contains("[file shot.png: could not be placed: sandbox write failed]")
    );
    assert!(matches!(&parts[1], Part::Media(m) if m.media_type == MediaType::Png));
}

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
