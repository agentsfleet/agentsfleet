-- Locks the owning fleet (`FOR KEY SHARE`) then the root `loops.threads` row
-- (`FOR NO KEY UPDATE`), enforcing `fleet.fleets -> loops.threads -> loops.runs`.
--
-- $1 root_thread_id · $2 fleet_id · $3 workspace_id
WITH fleet AS MATERIALIZED (
    SELECT f.id
      FROM fleet.fleets f
     WHERE f.id = $2::uuid
       AND f.workspace_id = $3::uuid
       FOR KEY SHARE OF f
)
SELECT s.id
  FROM fleet f
  JOIN loops.threads s
    ON s.id = $1::uuid
   AND s.fleet_id = f.id
   AND s.workspace_id = $3::uuid
   FOR NO KEY UPDATE OF s
