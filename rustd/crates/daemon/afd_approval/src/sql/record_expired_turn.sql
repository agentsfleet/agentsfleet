-- Records an idempotent history-only continuation receipt in `loops.done_turns`
-- when an approval gate expires, so `continued_by_turn_id` and chat history
-- deterministically reflect the timeout without starting a runner turn.
-- $1 fleet_id · $2 workspace_id · $3 turn_id · $4 producer · $5 producer_key ·
-- $6 payload_digest · $7 actor · $8 kind · $9 status · $10 request_json · $11 answer_text
WITH parent AS (
    SELECT p.thread_id, COALESCE(p.root_turn_id, p.id) AS root_turn_id
    FROM (
        SELECT a.id, a.thread_id, a.root_turn_id
        FROM loops.active_turns a
        WHERE a.id = $3 AND a.fleet_id = $1
        UNION ALL
        SELECT d.id, d.thread_id, d.root_turn_id
        FROM loops.done_turns d
        WHERE d.id = $3 AND d.fleet_id = $1
    ) p
    LIMIT 1
)
INSERT INTO loops.done_turns
  (id, thread_id, fleet_id, workspace_id, kind, actor, status,
   producer, producer_key, payload_digest, request_json,
   answer_text, resumes_turn_id, root_turn_id,
   opened_at, settled_at, opening_counted, created_at)
SELECT uuidv7(),
       COALESCE((SELECT thread_id FROM parent), $1),
       $1, $2, $8, $7, $9,
       $4, $5, $6, $10::jsonb,
       $11, $3, COALESCE((SELECT root_turn_id FROM parent), $3),
       now(), now(), TRUE, now()
WHERE EXISTS (SELECT 1 FROM loops.threads l WHERE l.id = COALESCE((SELECT thread_id FROM parent), $1))
ON CONFLICT ON CONSTRAINT uq_done_turns_thread_id_producer_producer_key DO NOTHING
RETURNING id
