//! What the link does with a notification it cannot place.
#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::time::Duration;

use base64::Engine as _;
use bytes::Bytes;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;

use crate::client::tests::started;
use af_guest_wire::protocol::{NOTIFY_EXITED, NOTIFY_OUTPUT};
use af_guest_wire::{Ending, Stream};

/// How long a test waits for anything that should be prompt.
const PATIENCE: Duration = Duration::from_secs(10);
/// The process [`started`] answers its spawn with.
const PROCESS: u64 = 7;

/// `data` as the output notification of `process` on standard output.
fn output(process: u64, data: &str) -> Value {
    let encoded = base64::prelude::BASE64_STANDARD.encode(data);
    json!({
        "jsonrpc": "2.0",
        "method": NOTIFY_OUTPUT,
        "params": { "process_id": process, "stream": "stdout", "data": encoded },
    })
}

/// `process` ending, as the guest agent says it, with status `code`.
fn exited(process: u64, code: i32) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": NOTIFY_EXITED,
        "params": { "process_id": process, "ending": { "kind": "exited", "code": code } },
    })
}

/// Output and an ending for a process the link no longer tracks, as a
/// process's last words after its end arrive, reach no one and cost the link
/// nothing: the process it does track reads its own output and its own end.
#[tokio::test]
async fn output_and_an_ending_for_a_process_the_link_does_not_track_are_dropped() {
    let (_client, mut agent, process) = started().await;
    let lines = [
        output(99, "nobody reads this"),
        exited(99, 7),
        output(PROCESS, "kept"),
        exited(PROCESS, 0),
    ];
    for line in lines {
        agent
            .get_mut()
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
    }

    let mut read = Vec::new();
    let ended = tokio::time::timeout(
        PATIENCE,
        process.ended(|stream, data| read.push((stream, data))),
    )
    .await
    .unwrap();

    assert_eq!(read, [(Stream::Stdout, Bytes::from_static(b"kept"))]);
    assert_eq!(ended, Some(Ending::Exited(0)));
}

#[tokio::test]
async fn duplicate_live_process_id_is_refused() {
    use crate::Spawn;
    use crate::api::GuestAgent as _;
    use crate::client::tests::answer;

    let (client, mut agent, _first) = started().await;
    let cmd = Spawn::program("true");
    let (second, _) = tokio::time::timeout(PATIENCE, async {
        tokio::join!(
            client.spawn(&cmd),
            answer(&mut agent, json!({ "process_id": PROCESS })),
        )
    })
    .await
    .unwrap();
    let err = second.unwrap_err();
    assert!(err.wire_message().contains("duplicate live process_id"));
}
