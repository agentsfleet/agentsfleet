//! What a summary leaves word for word: the newest whole exchanges, by size.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "fixture failures must fail these boundary proofs loudly"
)]
use crate::support;

use af_context::{Compaction, Group, Plan, Window, execute, prepare};
use support::{Estimator, Model, Source, Store, identity};

const PINNED: u64 = 1_000;

/// The summary `source` needs in `window` first.
async fn first_summary(source: &mut Source, window: Window) -> Compaction {
    let mut estimator = Estimator { pinned: PINNED };
    let plan = prepare(
        source,
        &mut estimator,
        identity(),
        None,
        window,
        || false,
        |_| {},
    )
    .await
    .unwrap();
    let Plan::Compact(task) = plan else {
        panic!("the history is past the trigger");
    };
    task
}

/// The groups a request keeps once `source` fits `window`, and how many
/// summaries that took.
async fn settled(source: &mut Source, window: Window) -> (Vec<Group>, usize) {
    let mut store = Store::default();
    let mut model = Model {
        calls: 0,
        refuse: false,
    };
    loop {
        let mut estimator = Estimator { pinned: PINNED };
        let stored = store.checkpoint.clone();
        let plan = prepare(
            source,
            &mut estimator,
            identity(),
            stored,
            window,
            || false,
            |_| {},
        );
        match plan.await.unwrap() {
            Plan::Ready { groups, .. } => return (groups, model.calls),
            Plan::Compact(task) => {
                execute(task, &mut model, &mut store, || false, |_| {})
                    .await
                    .unwrap();
            }
        }
    }
}

/// A model of a million tokens whose conversation is budgeted `tokens`.
fn budgeted(tokens: u32) -> Window {
    Window::new(1_000_000, 1_000)
        .unwrap()
        .with_operating_tokens(tokens)
}

// Value: protects=the model reads its latest work as it happened after a
// summary; fails_when=a fixed number of exchanges stays, however small.
#[tokio::test]
async fn twenty_thousand_tokens_of_the_newest_exchanges_stay_word_for_word() {
    let mut source = Source::new(100, 1_000);
    let task = first_summary(&mut source, budgeted(100_000)).await;
    assert_eq!(task.groups.len(), 80);

    let mut source = Source::new(100, 1_000);
    let (kept, summaries) = settled(&mut source, budgeted(100_000)).await;
    assert_eq!((kept.len(), summaries), (20, 1));
    assert_eq!(kept[0].sequence, 81);
}

#[tokio::test]
async fn the_newest_exchange_stays_when_it_alone_is_past_twenty_thousand_tokens() {
    let mut source = Source::new(3, 30_000);
    let task = first_summary(&mut source, budgeted(100_000)).await;
    assert_eq!(task.groups.len(), 2);
}

#[tokio::test]
async fn an_exchange_over_the_budget_does_not_stay_beside_the_newest() {
    let mut source = Source::new(4, 15_000);
    source.groups[3].text = "x".repeat(6_000);
    let task = first_summary(&mut source, budgeted(50_000)).await;
    assert_eq!(task.groups.len(), 3, "21,000 tokens would stay otherwise");
}

// Value: protects=a small model is not summarized again and again; fails_when=
// twenty thousand tokens stay in a window that cannot hold them.
#[tokio::test]
async fn a_small_window_keeps_what_fits_it_after_one_summary() {
    let mut source = Source::new(9, 1_000);
    let window = Window::new(10_000, 1_000).unwrap();
    let (kept, summaries) = settled(&mut source, window).await;
    assert_eq!((kept.len(), summaries), (4, 1), "half of the 8,000 left");
    assert_eq!(kept[3].sequence, 9);
}

#[tokio::test]
async fn a_newest_exchange_that_alone_does_not_fit_is_summarized_with_the_rest() {
    let mut source = Source::new(3, 1_000);
    source.groups[2].text = "x".repeat(9_000);
    let (kept, summaries) = settled(&mut source, budgeted(10_000)).await;
    assert_eq!((kept.len(), summaries), (0, 1));
}

#[tokio::test]
async fn a_history_of_one_exchange_is_summarized_whole() {
    let mut source = Source::new(1, 9_000);
    let task = first_summary(&mut source, budgeted(10_000)).await;
    assert_eq!(task.groups.len(), 1);
}
