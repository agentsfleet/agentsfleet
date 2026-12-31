-- Atomically locks target lane `$1` (`FOR NO KEY UPDATE`), inserts a
-- `subagent_msg` into `loops.active_turns`, cancels matching armed timers in
-- `loops.timers` (`any` or `sender = $11`), and marks an idle target lane
-- ready (`ready_at = LEAST(COALESCE(ready_at, now()), now())`).
--
-- $1 target_lane_id · $2 fleet_id · $3 workspace_id · $4 message_id ·
-- $5 kind ('subagent_msg') · $6 actor · $7 turn_status ('received') ·
-- $8 request_json · $9 cancelled_lane_status ('cancelled') ·
-- $10 cancel_cond_any ('any') · $11 cancel_cond_sender ('sender') ·
-- $12 sender_lane_id · $13 idle_lane_status ('idle') · $14 producer ('subagent_message')
-- $15 task_lane_type ('task'). Task inbox selection matches the target's current generation.
WITH locked_target AS MATERIALIZED (
    SELECT l.id, l.fleet_id, l.workspace_id, l.thread_type, l.status, l.active_run_id, l.active_connection_id, l.run_expires_at
      FROM loops.threads l
     WHERE l.id = $1::uuid
       AND l.fleet_id = $2::uuid
       AND l.workspace_id = $3::uuid
       FOR NO KEY UPDATE
), live_target AS MATERIALIZED (
    SELECT id, fleet_id, workspace_id, thread_type, active_run_id, active_connection_id, run_expires_at,
           clock_timestamp() AS checked_at
      FROM locked_target WHERE status <> $9::text
), inserted_msg AS (
    INSERT INTO loops.active_turns
        (id, thread_id, fleet_id, workspace_id, kind, actor, status,
         producer, payload_digest, request_json, created_at, updated_at,
         durable_task_id, durable_task_generation)
    SELECT $4::uuid, lt.id, lt.fleet_id, lt.workspace_id, $5::text, $6::text,
           $7::text, $14::text, encode(sha256(convert_to($8::jsonb::text, 'UTF8')), 'hex'),
           $8::jsonb, now(), now(), task.id, task.generation
      FROM live_target lt
      LEFT JOIN fleet.tasks task ON lt.thread_type = $15::text
       AND task.id = lt.id AND task.fleet_id = lt.fleet_id AND task.workspace_id = lt.workspace_id
    RETURNING id
), cancelled_timers AS (
    UPDATE loops.timers t
       SET cancelled_at = now(),
           updated_at = now()
      FROM live_target lt
     WHERE t.thread_id = lt.id
       AND t.cancelled_at IS NULL
       AND t.fired_at IS NULL
       AND (
           t.cancel_condition = $10::text
           OR (t.cancel_condition = $11::text AND t.cancel_sender_id = $12::uuid)
       )
    RETURNING t.id
), woke_lane AS (
    UPDATE loops.threads l
       SET ready_at = LEAST(COALESCE(l.ready_at, now()), now()),
           status = $13::text,
           updated_at = now()
      FROM live_target lt
     WHERE l.id = lt.id
       AND lt.active_run_id IS NULL
       AND lt.active_connection_id IS NULL
       AND lt.run_expires_at <= lt.checked_at
       AND EXISTS (SELECT 1 FROM inserted_msg)
    RETURNING l.id
)
SELECT EXISTS (SELECT 1 FROM locked_target) AS found,
       EXISTS (SELECT 1 FROM inserted_msg) AS delivered,
       EXISTS (SELECT 1 FROM woke_lane) AS woke,
       (SELECT count(*)::bigint FROM cancelled_timers) AS cancelled_timers
