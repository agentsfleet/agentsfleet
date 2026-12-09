//! The chat callback receives answer pieces in the order they arrive.

use super::*;

#[tokio::test]
async fn the_text_callback_receives_each_answer_piece_across_prompts() {
    let first = vec![
        Ok(Chunk::Text {
            kind: TextKind::Reasoning,
            text: "private reasoning".into(),
        }),
        Ok(Chunk::Text {
            kind: TextKind::Answer,
            text: "to".into(),
        }),
        Ok(Chunk::Text {
            kind: TextKind::Answer,
            text: "ml".into(),
        }),
        Ok(Chunk::End(End::default())),
    ];
    let model = Script::new([first, answering("serde")]);
    let sent = Arc::clone(&model.sent);
    let (note, _) = Note::new();
    let received = Mutex::new(Vec::new());
    let mut chat = Chat::new(model, INSTRUCTIONS)
        .on_text(|piece| lock(&received).push(piece.to_owned()))
        .with_tools(noting(note));

    assert_eq!(answered(&chat.prompt(QUESTION).await), Some("toml"));
    assert_eq!(
        answered(&chat.prompt("Which crate serializes it?").await),
        Some("serde")
    );
    assert_eq!(*lock(&received), ["to", "ml", "serde"]);
    let expected = (
        format!("{INSTRUCTIONS}\n\nUse note to record a requested line."),
        vec!["note".to_owned()],
    );
    assert_eq!(*lock(&sent), [expected.clone(), expected]);
    assert!(format!("{chat:?}").starts_with("Chat {"));
}

#[tokio::test]
async fn the_callback_streams_an_answer_with_tool_guidance_and_optional_chat_instructions() {
    let guidance = "Use note to record a requested line.";
    for (instructions, expected) in [
        ("", guidance.to_owned()),
        (INSTRUCTIONS, format!("{INSTRUCTIONS}\n\n{guidance}")),
    ] {
        let (note, _) = Note::new();
        let model = Script::new([answering("toml")]);
        let sent = Arc::clone(&model.sent);
        let received = Mutex::new(Vec::new());
        let mut chat = Chat::new(model, instructions)
            .on_text(|text| lock(&received).push(text.to_owned()))
            .with_tools(noting(note));

        assert_eq!(answered(&chat.prompt(QUESTION).await), Some("toml"));
        assert_eq!(*lock(&received), ["toml"]);
        assert_eq!(*lock(&sent), [(expected, vec!["note".to_owned()])]);
    }
}
