-- A seeded event has no producer behind it, so it is opened and settled at birth
-- directly in append-only `loops.done_turns`: no assignment takes it.
INSERT INTO loops.done_turns
  (thread_id, fleet_id, workspace_id, id, actor, kind, status, request_json,
   answer_text, failure_reason, opened_at, settled_at, created_at)
VALUES ($1, $1, $2, $3, $4, $5, $6, $7::jsonb, $9, $10,
        coalesce($8::timestamptz, now()), coalesce($8::timestamptz, now()),
        coalesce($8::timestamptz, now()))
RETURNING id
