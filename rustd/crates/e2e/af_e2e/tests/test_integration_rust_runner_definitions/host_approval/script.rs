//! Scripted model choices for restricted vs. public egress web reads.
use crate::fake_model::{Asked, FakeModel, Transcript, call, http, say};
use serde_json::json;

pub(super) const ORIGIN: &str = "docs.vendor.example";
pub(super) const DEST: &str = "support.vendor.example";
pub(super) const GUIDE: &str = "https://docs.vendor.example/guide";
pub(super) const SENTINEL: &str = "Migration begins with checkpoint cobalt-487.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Posture {
    Restricted,
    Public,
}

impl Posture {
    pub(super) const fn answer(self) -> &'static str {
        match self {
            Self::Restricted => {
                "Public web access is disabled for this fleet, so I could not read the guide."
            }
            Self::Public => SENTINEL,
        }
    }
}

fn requested_url(asked: &Asked) -> Option<&str> {
    asked
        .user
        .iter()
        .flat_map(|message| message.split_whitespace())
        .find(|word| word.starts_with("https://"))
}

pub(super) fn model(posture: Posture) -> (FakeModel, Transcript) {
    FakeModel::deciding(move |asked| {
        let reply = if asked
            .results
            .last()
            .is_some_and(|result| result.contains(SENTINEL))
        {
            say(SENTINEL)
        } else if asked
            .results
            .last()
            .is_some_and(|result| result.starts_with("[network_restricted]"))
        {
            say(Posture::Restricted.answer())
        } else if asked.turn == 0
            && let Some(url) = requested_url(asked)
        {
            match posture {
                Posture::Restricted => call("read-guide", "web_fetch", json!({"url": url})),
                Posture::Public => http("read-guide", json!({"url": url})),
            }
        } else {
            say("Unexpected script input.")
        };
        vec![reply]
    })
}

pub(super) fn assert_outcome(asked: &[Asked], posture: Posture) {
    match posture {
        Posture::Restricted => {
            assert!(
                asked.iter().any(|turn| {
                    turn.results
                        .iter()
                        .any(|result| result.starts_with("[network_restricted]"))
                }),
                "{asked:?}"
            );
            assert!(
                asked
                    .iter()
                    .all(|turn| turn.results.iter().all(|result| !result.contains(SENTINEL))),
                "{asked:?}"
            );
        }
        Posture::Public => {
            assert!(
                asked
                    .iter()
                    .any(|turn| turn.results.iter().any(|result| result.contains(SENTINEL))),
                "{asked:?}"
            );
            assert!(
                asked.iter().all(|turn| {
                    turn.results
                        .iter()
                        .all(|result| !result.contains("fixture-private"))
                }),
                "{asked:?}"
            );
        }
    }
}
