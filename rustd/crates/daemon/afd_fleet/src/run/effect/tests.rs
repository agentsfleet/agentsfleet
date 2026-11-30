//! The effect key names a turn's call as every run of the turn would ask it.

use af_core::id::Uuid7;

use super::{Effect, Landing, asked};

const TURN: &str = "019f0000-0000-7000-8000-000000000003";
const OTHER_TURN: &str = "019f0000-0000-7000-8000-000000000004";

fn effect<'a>(item_id: &'a Uuid7, call_number: u64, fence: u64, call: &'a str) -> Effect<'a> {
    Effect {
        item_id,
        call_number,
        fencing_token: fence,
        tool: "message",
        call,
        landing: Landing::OncePerTurn,
    }
}

fn id(raw: &str) -> Uuid7 {
    Uuid7::parse(raw).unwrap_or_else(|_unparsed| unreachable!("a fixture id parses"))
}

// Value: protects=a replacement run's call keys as the dead run's did;
// fails_when=the key folds in the run's fence, item or call number, or
// ignores the turn or what the call asks; why_new=claims were keyed by run;
// seam=the request body as the handler reads it.
#[test]
fn a_replacement_runs_call_keys_as_the_dead_runs_and_no_other_does() {
    let dead = asked(
        br#"{"fencing_token":4,"item_id":"a","call_number":3,"text":"hi"}"#,
        &[],
    );
    let replacement = asked(
        br#"{"fencing_token":9,"item_id":"b","call_number":1,"text":"hi"}"#,
        &[],
    );
    assert_eq!(dead, replacement, "what differs between runs is dropped");
    let (one, two) = (
        id("019f0000-0000-7000-8000-0000000000a1"),
        id("019f0000-0000-7000-8000-0000000000a2"),
    );
    let turn = id(TURN);
    let first = effect(&one, 3, 4, &dead).key(&turn);
    assert_eq!(first, effect(&two, 1, 9, &replacement).key(&turn));
    assert_ne!(first, effect(&one, 3, 4, &dead).key(&id(OTHER_TURN)));
    let other = asked(br#"{"text":"bye"}"#, &[]);
    assert_ne!(first, effect(&one, 3, 4, &other).key(&turn));
    let member = asked(
        br#"{"text":"hi"}"#,
        &["019f0000-0000-7000-8000-0000000000b1"],
    );
    assert_ne!(dead, member, "a path member is part of the call");
}

// Value: protects=a call whose body is not a JSON object is keyed by what it
// says, so no fence is dropped from it and nothing is invented for it;
// fails_when=the per-run fields are looked up in a body that has none, or an
// unreadable body keys as an object; why_new=only object bodies had a case;
// seam=the request body as the handler reads it.
#[test]
fn a_body_that_is_not_an_object_asks_exactly_what_it_says() {
    assert_eq!(asked(br#"[1,"two"]"#, &[]), r#"[1,"two"]"#);
    assert_eq!(asked(b"7", &["member"]), "7\nmember");
    assert_eq!(
        asked(b"not json", &[]),
        "null",
        "an unreadable body is null"
    );
}
