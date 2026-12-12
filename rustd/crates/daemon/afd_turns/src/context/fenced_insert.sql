-- A run's first compaction save, written only while the run holds its lane at its fence.
--
-- $1 lane · $2 version · $3 document · $4 expected version · $5 attempt · $6 runner ·
-- $7 fence · $8 the live run status
WITH locked_lane AS MATERIALIZED (
    SELECT t.id, t.fencing_token
      FROM loops.threads t
     WHERE t.id = $1 AND t.fencing_token = $7
       FOR SHARE OF t
), holder AS MATERIALIZED (
    SELECT r.id
      FROM loops.runs r
      JOIN locked_lane t
        ON t.id = r.thread_id AND t.fencing_token = r.fencing_token
     WHERE r.id = $5 AND r.fleet_id = $1 AND r.runner_id = $6
       AND r.fencing_token = $7 AND r.status = $8
       AND r.durable_task_id IS NULL
       FOR SHARE OF r
)
INSERT INTO loops.compactions
    (thread_id, resource_version, document, created_at, updated_at)
SELECT $1, $2, $3, now(), now()
  FROM holder
 WHERE $4::bigint = 0
ON CONFLICT DO NOTHING
