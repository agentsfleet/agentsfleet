-- A run's first save: the insert `insert.sql` makes, written only while the run holds its
-- thread at its fence, share-locked for the reason `fenced_update.sql` gives. A run names its
-- thread by its fleet.
--
-- $1 thread · $2 version · $3 document · $4 expected version · $5 run · $6 runner ·
-- $7 fence · $8 the live run status
-- Lock order is the thread, then the run, as renewal (`renew_batch.sql`) and settlement
-- (`settle_run.sql`) take them: each is its own `MATERIALIZED` step, so the run is locked
-- only once the thread is, and a save never waits on a renewal that waits on it.
WITH locked_thread AS MATERIALIZED (
    SELECT t.id, t.fencing_token
      FROM thread.threads t
     WHERE t.id = $1 AND t.fencing_token = $7
       FOR SHARE OF t
), holder AS MATERIALIZED (
    SELECT r.id
      FROM thread.runs r
      JOIN locked_thread t
        ON t.id = COALESCE(r.durable_task_id, r.fleet_id) AND t.fencing_token = r.fencing_token
     WHERE r.id = $5 AND r.fleet_id = $1 AND r.runner_id = $6
       AND r.fencing_token = $7 AND r.status = $8
       AND r.durable_task_id IS NULL
       FOR SHARE OF r
)
INSERT INTO thread.compactions
    (thread_id, resource_version, document, created_at, updated_at)
SELECT $1, $2, $3, now(), now()
  FROM holder
 WHERE $4::bigint = 0
ON CONFLICT DO NOTHING
