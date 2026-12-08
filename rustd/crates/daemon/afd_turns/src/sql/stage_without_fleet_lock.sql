-- Stages an internal turn (such as a durable task stop report) without locking
-- `fleet.fleets` (`FOR NO KEY UPDATE`), avoiding AB-BA deadlocks with fleet
-- archive/delete when the caller already holds `thread.runs` or
-- `fleet.durable_tasks`.
--
-- $1 row_id · $2 thread_id · $3 workspace_id · $4 producer · $5 producer_key ·
-- $6 payload_digest · $7 actor · $8 kind · $9 status · $10 request_json ·
-- $11 reply_provider · $12 reply_address · $13 answer already shown on the originating turn
INSERT INTO thread.turns
    (id, thread_id, workspace_id, producer, producer_key, payload_digest,
     actor, kind, status, request_json,
     reply_provider, reply_address, answer_text, settled_at, created_at, updated_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::jsonb, $11, $12, $13, CASE WHEN $13::text IS NOT NULL THEN now() END, now(), now())
ON CONFLICT (producer, producer_key) DO NOTHING
RETURNING id
