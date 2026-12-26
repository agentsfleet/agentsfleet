//! A file a run could not hand back, and what its reply says of it.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use crate::test_support::{
    Behaviour, FLEET_ID, FakeAgent, FakeEngine, RUN_ID, Rig, daemon, payload, reported,
};

#[tokio::test(start_paused = true)]
async fn generated_file_with_a_path_too_long_to_keep_is_named_in_the_reply() {
    let mut rig = Rig::new(
        daemon(|_| None),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Delivery),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let answer = reported(&rig.calls());
    // The fixture's last path is longer than an index row holds.
    let told = answer["response_text"].as_str().unwrap();
    assert!(
        told.ends_with(
            "far.csv)\n\nThe file \"far.csv\" was not delivered: its path is 3018 bytes long, and \
             at most 2668 can be kept. Give it a shorter path and ask again."
        ),
        "{told}"
    );
}
