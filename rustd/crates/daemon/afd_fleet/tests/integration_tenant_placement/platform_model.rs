use super::*;

/// Work on the platform model never reaches a
/// tenant runner, and a platform runner still takes it.
// Value: protects=the platform key stays on platform hosts; fails_when=the
// head's model test is dropped from the scan or the assignment; why_new=the model filter;
// seam=none.
#[tokio::test]
async fn platform_model_work_never_reaches_a_tenant_runner() {
    let fixtures = Fixtures::create().await;
    let runs = fixtures.runs();
    let t = Owner::new();
    let fleet = t.fleet(&fixtures, FleetModel::Platform).await;
    let t_runner = tenant_runner(&fixtures, &t.tenant, &t.tag).await;

    for poll in 1..=2 {
        assert!(
            select_fleet(&runs, &t_runner, &fleet).await.is_none(),
            "poll {poll}: no candidate"
        );
    }
    assert!(!thread_taken(&fixtures, &fleet).await, "no thread write");
    assert!(
        !assign_head(&fixtures, &fleet, &t_runner).await,
        "the assignment alone refuses too"
    );
    assert_eq!(runs_of(&fixtures, &t_runner).await, 0, "no run");

    let p_runner = platform_runner(&fixtures, &t.tag).await;
    let held = select_fleet(&runs, &p_runner, &fleet)
        .await
        .expect("a platform runner takes it");
    assert!(issue(&fixtures, &runs, &p_runner, &held, &t.tenant, PLATFORM).await);
    fixtures.cleanup().await;
}

/// A tenant host is refused platform-posture work
/// under the host lock, even when handed it directly.
// Value: protects=issue's posture re-check; fails_when=`tenant_owned` stops
// reaching issue; why_new=the posture re-check; seam=an Acquired handed straight to issue.
#[tokio::test]
async fn issue_refuses_platform_posture_on_a_tenant_runner() {
    let fixtures = Fixtures::create().await;
    let runs = fixtures.runs();
    let t = Owner::new();
    let fleet = t.fleet(&fixtures, FleetModel::Tenant).await;
    let t_runner = tenant_runner(&fixtures, &t.tenant, &t.tag).await;
    let held = select_fleet(&runs, &t_runner, &fleet)
        .await
        .expect("T's runner is assigned");

    let captured = af_core::test_util::trace::Capture::install();
    let issued = issue(&fixtures, &runs, &t_runner, &held, &t.tenant, PLATFORM).await;
    let refused = captured.only("runner_placement_refused");
    drop(captured);

    assert!(!issued, "platform posture never issues to a tenant host");
    assert_eq!(runs_of(&fixtures, &t_runner).await, 0);
    assert_eq!(refused.field("reason"), Some("platform_model"));
    fixtures.cleanup().await;
}

/// Runs one statement about `fleet` or a turn, on a connection borrowed
/// for that statement.
async fn execute(fixtures: &Fixtures, statement: &'static str, id: &Uuid7) {
    sqlx::query(statement)
        .bind(id)
        .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
        .await
        .expect("the fixture statement runs");
}

// Value: protects=a hold keeps a fleet for its tenant holder even after its
// head moves to the platform model, and only its expiry frees the fleet for a
// platform runner; fails_when=the model filter or the hold rule drops the
// other; why_new=the model filter; seam=the thread's hold, set as a report leaves it.
#[tokio::test]
async fn held_fleet_on_the_platform_model_waits_for_its_hold() {
    let fixtures = Fixtures::create().await;
    let runs = fixtures.runs();
    let t = Owner::new();
    let fleet = t.fleet(&fixtures, FleetModel::Tenant).await;
    let t_runner = tenant_runner(&fixtures, &t.tenant, &t.tag).await;
    let first = select_fleet(&runs, &t_runner, &fleet)
        .await
        .expect("T's runner takes its fleet");
    assert!(issue(&fixtures, &runs, &t_runner, &first, &t.tenant, SELF_MANAGED).await);
    execute(
        &fixtures,
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *) \
         INSERT INTO loops.done_turns \
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                opened_at, interpreted_at, clock_timestamp(), durable_task_id, \
                durable_task_generation, durable_task_activity, durable_task_activity_sequence, \
                (opened_at IS NOT NULL), created_at FROM moved",
        &first.turn_id,
    )
    .await;
    execute(
        &fixtures,
        "UPDATE loops.threads \
         SET run_expires_at = clock_timestamp() - interval '1 second', \
             active_run_id = NULL, active_connection_id = NULL, status = 'idle', \
             ready_at = (SELECT MIN(created_at) FROM loops.active_turns WHERE thread_id = loops.threads.id) \
         WHERE fleet_id = $1",
        &fleet,
    )
    .await;
    sqlx::query(
        "INSERT INTO runner.parks (thread_id, runner_id, expires_at, created_at, updated_at) \
         VALUES ($1, $2, clock_timestamp() + interval '10 minutes', now(), now()) \
         ON CONFLICT (thread_id) DO UPDATE \
         SET runner_id = EXCLUDED.runner_id, expires_at = EXCLUDED.expires_at, updated_at = now()",
    )
    .bind(&fleet)
    .bind(&t_runner)
    .execute(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("seed tenant park");

    fixtures.set_model(&fleet, None).await;
    crate::queue::enqueue(
        &fixtures.database,
        &fleet,
        &t.workspace,
        ACTOR,
        "chat",
        REQUEST_JSON,
        fixtures.enrolled_at(),
    )
    .await;
    let p_runner = platform_runner(&fixtures, &t.tag).await;
    assert!(
        select_fleet(&runs, &p_runner, &fleet).await.is_none(),
        "the tenant holder's live hold keeps the fleet"
    );
    assert!(
        select_fleet(&runs, &t_runner, &fleet).await.is_none(),
        "and the holder cannot take platform-model work"
    );

    execute(
        &fixtures,
        "UPDATE runner.parks SET expires_at = clock_timestamp() - interval '1 second' \
         WHERE thread_id = $1",
        &fleet,
    )
    .await;
    let taken = select_fleet(&runs, &p_runner, &fleet)
        .await
        .expect("once the hold expires, a platform runner takes the fleet");
    assert!(issue(&fixtures, &runs, &p_runner, &taken, &t.tenant, PLATFORM).await);
    fixtures.cleanup().await;
}
