//! Fold response truncation keeps the oldest inputs within a byte budget.

use super::{FoldResponse, FoldedInput};

fn inputs(texts: &[&'static str]) -> FoldResponse<'static> {
    FoldResponse {
        inputs: (1..)
            .zip(texts)
            .map(|(sequence, text)| FoldedInput {
                turn_id: "e".into(),
                sequence,
                text: (*text).into(),
            })
            .collect(),
    }
}

/// The oldest inputs that fit are kept, measured as the reply serializes,
/// and one byte less drops the last of them.
#[test]
fn a_reply_keeps_the_oldest_inputs_that_fit_its_bytes() -> Result<(), serde_json::Error> {
    let whole = inputs(&["one", "two", "three"]);
    let two = serde_json::to_string(&inputs(&["one", "two"]))?.len();
    for (bytes_max, kept) in [(two, 2), (two - 1, 1), (usize::MAX, 3)] {
        let mut reply = whole.clone();
        reply.keep_within(bytes_max)?;
        assert_eq!(
            Some(reply.inputs.as_slice()),
            whole.inputs.get(..kept),
            "{bytes_max}"
        );
        assert!(kept == 1 || serde_json::to_string(&reply)?.len() <= bytes_max);
    }
    Ok(())
}

/// A first input larger than the room is still sent, alone: a run is never
/// answered with nothing while a message waits.
#[test]
fn a_reply_always_keeps_its_first_input() -> Result<(), serde_json::Error> {
    let mut reply = inputs(&["far too long for the room", "next"]);
    reply.keep_within(1)?;
    assert_eq!(
        reply
            .inputs
            .iter()
            .map(|input| input.sequence)
            .collect::<Vec<_>>(),
        [1]
    );
    let mut empty = FoldResponse::default();
    empty.keep_within(1)?;
    assert_eq!(empty, FoldResponse::default());
    Ok(())
}
