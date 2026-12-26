//! Perplexity-style mention routing table, proven with no datastore.
#![expect(clippy::expect_used, reason = "tests assert by panicking")]

use af_core::id::Uuid7;

use super::{Notice, Route, route};
use crate::slack::Subscriber;

const IDS: [&str; 3] = [
    "019feca5-bc9b-72e8-b71f-e2714f6b0121",
    "019feca5-bc9b-72e8-b71f-e2714f6b0122",
    "019feca5-bc9b-72e8-b71f-e2714f6b0123",
];

fn active(nth: usize, name: &str) -> Subscriber {
    Subscriber {
        fleet: Uuid7::parse(IDS.get(nth).expect("fixture id")).expect("v7 id"),
        workspace: Uuid7::parse(IDS[0]).expect("v7 id"),
        name: name.to_owned(),
        runnable: true,
    }
}

fn archived(nth: usize, name: &str) -> Subscriber {
    Subscriber {
        fleet: Uuid7::parse(IDS.get(nth).expect("fixture id")).expect("v7 id"),
        workspace: Uuid7::parse(IDS[0]).expect("v7 id"),
        name: name.to_owned(),
        runnable: false,
    }
}

#[test]
fn routing_table_is_total() {
    assert_eq!(route(&[], "incident why did CI fail?"), Route::Unconfigured);

    // One active fleet answers both addressed and unaddressed mentions.
    let one = [active(0, "responder")];
    assert_eq!(
        route(&one, "responder: why?"),
        Route::Addressed {
            fleet: &one[0],
            message: "why?"
        }
    );
    assert_eq!(
        route(&one, "why did CI fail?"),
        Route::Sole {
            fleet: &one[0],
            message: "why did CI fail?"
        }
    );

    // Multiple active fleets: addressed routes directly, unaddressed prompts Choose.
    let several = [active(0, "responder"), active(1, "reviewer")];
    assert_eq!(
        route(&several, "Reviewer, look at this"),
        Route::Addressed {
            fleet: &several[1],
            message: "look at this"
        }
    );
    assert_eq!(
        route(&several, "look at this"),
        Route::Notice(Notice::Choose {
            fleets: vec![&several[0], &several[1]]
        })
    );

    // Named archived fleet earns Notice::Archived; unaddressed with only archived -> Unconfigured.
    let with_archived = [archived(0, "responder")];
    assert_eq!(
        route(&with_archived, "responder why?"),
        Route::Notice(Notice::Archived {
            fleet: &with_archived[0]
        })
    );
    assert_eq!(route(&with_archived, "why?"), Route::Unconfigured);

    // Mix of archived + one active fleet: unaddressed routes cleanly to the sole active fleet.
    let mixed = [archived(0, "old"), active(1, "current")];
    assert_eq!(
        route(&mixed, "why did CI fail?"),
        Route::Sole {
            fleet: &mixed[1],
            message: "why did CI fail?"
        }
    );
}

#[test]
fn case_folded_duplicates_never_route() {
    let twins = [active(0, "Incident"), active(1, "incident")];
    for text in ["incident why?", "INCIDENT: why?", "Incident, why?"] {
        assert_eq!(
            route(&twins, text),
            Route::Notice(Notice::Ambiguous {
                fleets: vec![&twins[0], &twins[1]]
            }),
            "`{text}` names two fleets"
        );
    }
}

#[test]
fn addressed_name_is_stripped_from_the_message() {
    let one = [active(0, "responder")];
    for (text, expected) in [
        ("responder: why  did\tit fail?", "why  did\tit fail?"),
        (
            "  responder,   open https://github.com/a/b/actions/runs/1",
            "open https://github.com/a/b/actions/runs/1",
        ),
        ("responder", ""),
    ] {
        assert_eq!(
            route(&one, text),
            Route::Addressed {
                fleet: &one[0],
                message: expected
            },
            "`{text}`"
        );
    }
}

#[test]
fn an_empty_or_bare_punctuation_mention_is_unaddressed() {
    let one = [active(0, "responder")];
    for text in ["", "   ", ":", ","] {
        assert!(
            matches!(route(&one, text), Route::Sole { .. }),
            "`{text}` names nobody"
        );
    }
}

#[test]
fn every_notice_kind_spells_itself_apart() {
    let fleet = active(0, "responder");
    let kinds = [
        Notice::Ambiguous { fleets: vec![] }.kind(),
        Notice::Choose { fleets: vec![] }.kind(),
        Notice::Archived { fleet: &fleet }.kind(),
    ];
    let distinct: std::collections::BTreeSet<&str> = kinds.into_iter().collect();
    assert_eq!(distinct.len(), kinds.len(), "{kinds:?}");
}
