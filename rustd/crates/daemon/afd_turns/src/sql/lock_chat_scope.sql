-- Locks the owning fleet (`FOR KEY SHARE`), the chat lane's intake advisory lock,
-- and its chat thread (`FOR NO KEY UPDATE`) before `Precondition::holds`
-- (`loops.runs FOR SHARE`), enforcing the total lock order
-- `fleet.fleets -> advisory(lane, 3) -> loops.threads -> loops.runs`.
--
-- $1 fleet_id · $2 workspace_id
WITH fleet AS MATERIALIZED (
    SELECT f.id
      FROM fleet.fleets f
     WHERE f.id = $1::uuid
       AND f.workspace_id = $2::uuid
       FOR KEY SHARE OF f
), intake_lock AS MATERIALIZED (
    SELECT f.id,
           pg_advisory_xact_lock(hashtextextended(f.id::text, 3)) AS _intake_lock
      FROM fleet f
), thread AS MATERIALIZED (
    SELECT s.id
      FROM intake_lock f
      JOIN loops.threads s
        ON s.id = f.id
       AND s.fleet_id = f.id
       FOR NO KEY UPDATE OF s
)
SELECT (SELECT count(*) FROM fleet) AS fleet_locked,
       (SELECT count(*) FROM thread) AS thread_locked
