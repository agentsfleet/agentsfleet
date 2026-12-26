//! How many calls the guest agent has at once, and what the others wait for.

use std::time::Duration;

use serde_json::json;
use tokio::io::BufReader;

use super::Client;
use super::tests::{next_call, nothing_listed, say};
use crate::GuestAgent as _;
use af_guest_wire::Sizes;

/// How long a call may take once it has its turn.
const DEADLINE: Duration = Duration::from_secs(30);
/// How long the guest agent here takes over each turn's calls.
const ANSWER_TIME: Duration = Duration::from_secs(20);

// Value: protects=a step that asks for many reads at once gets every one;
// fails_when=they all reach the sandbox together, or the last ones spend their
// deadline waiting for the first; seam=the client over an in-memory link, on a
// paused clock.
#[tokio::test(start_paused = true)]
async fn calls_past_the_eighth_wait_their_turn_and_keep_their_whole_deadline() {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let client = Client::linked(Box::new(ours), None, DEADLINE, Sizes::DEFAULT);
    let mut agent = BufReader::new(theirs);
    let reads = futures_util::future::join_all((0..24).map(|_call| client.list_dir(".")));
    let answering = async {
        for turn in 0..3 {
            let mut asked = Vec::new();
            for _call in 0..8 {
                asked.push(next_call(&mut agent).await);
            }
            let ninth = tokio::time::timeout(ANSWER_TIME, next_call(&mut agent)).await;
            assert!(ninth.is_err(), "turn {turn}: {ninth:?}");
            for call in asked {
                let answer = json!({ "result": nothing_listed(), "id": call.get("id") });
                say(&mut agent, answer).await;
            }
        }
    };

    let (listed, ()) = tokio::join!(reads, answering);

    assert_eq!(listed.len(), 24);
    for listing in listed {
        assert!(listing.is_ok(), "{listing:?}");
    }
}
