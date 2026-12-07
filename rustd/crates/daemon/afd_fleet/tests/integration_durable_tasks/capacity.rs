//! No per-fleet unfinished-task count cap exists (`M265_001` §6): a fleet admits
//! more than sixteen unfinished tasks and replays any binding cleanly.

use af_wire::durable_task::DurableTaskLimits;
use afd_fleet::durable_task::DurableTaskLifecycle as _;

use super::fixture::{Case, exercise};

#[tokio::test]
async fn a_fleet_admits_more_than_sixteen_unfinished_tasks_with_no_cap() {
    exercise(async |case| {
        let first = case
            .tasks
            .bind(case.run(), &case.plan("first-three", 3))
            .await
            .expect("first goals");
        assert_eq!(first.items.len(), 3);
        let mut last_plan = None;
        let mut last_reply = None;
        for round in 1..6 {
            let source = case.assigned_source().await;
            let plan = Case::source_plan(
                source,
                &format!("more-goals-{round}"),
                3,
                DurableTaskLimits::default(),
            );
            let reply = case
                .tasks
                .bind(case.run(), &plan)
                .await
                .expect("more queued goals");
            assert_eq!(reply.items.len(), 3);
            assert!(!reply.replayed);
            last_plan = Some(plan);
            last_reply = Some(reply);
        }
        assert_eq!(case.counts().await.0, 18, "18 unfinished tasks admitted");
        let plan = last_plan.expect("last plan");
        let reply = last_reply.expect("last reply");
        let second = case
            .tasks
            .bind(case.run(), &plan)
            .await
            .expect("stable replay");
        assert!(second.replayed);
        assert_eq!(second.items, reply.items);
        let page = case
            .tasks
            .list(&case.scope, None, 20)
            .await
            .expect("list unfinished tasks");
        assert_eq!(page.items.len(), 18);
    })
    .await;
}
