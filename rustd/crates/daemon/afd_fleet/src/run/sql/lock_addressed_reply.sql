-- A pair of fleets can answer one another concurrently. Lock both chat
-- lanes in the same order before the report claims its own lane.
WITH address AS MATERIALIZED (
    SELECT (a.request_json ->> 'reply_to_fleet_id')::uuid AS origin,
           COALESCE(a.root_turn_id, a.id) AS root_id
    FROM loops.active_turns a
    WHERE a.id = $3 AND a.workspace_id = $1 AND a.fleet_id = $2
      AND a.producer IN ('steer', 'question_answer') AND a.thread_id = $2
), pair AS MATERIALIZED (
    SELECT f.id, f.name, f.status
    FROM fleet.fleets f
    JOIN identity.lock_workspace($1) w ON w.id = f.workspace_id
    WHERE f.id IN ($2, (SELECT origin FROM address))
    ORDER BY f.id FOR SHARE OF f
), lanes AS MATERIALIZED (
    SELECT t.id FROM loops.threads t
    JOIN pair p ON p.id = t.fleet_id AND t.id = p.id
    ORDER BY t.id FOR NO KEY UPDATE OF t
)
SELECT origin.id AS fleet, sender.name AS sender_name, a.root_id FROM pair sender
CROSS JOIN address a
JOIN pair origin ON origin.id = a.origin AND origin.status = $4
WHERE sender.id = $2 AND (SELECT count(*) FROM lanes) = 2
