-- Locks the owning fleet (`FOR KEY SHARE`) and thread (`FOR NO KEY UPDATE`) before
-- `Precondition::holds` (`loops.runs FOR SHARE`), enforcing the global
-- `fleet.fleets -> loops.threads -> loops.runs` lock DAG on guarded timer writes.
--
-- $1 fleet_id (nullable) · $2 thread_id (nullable)
WITH fleet AS MATERIALIZED (
    SELECT f.id
      FROM fleet.fleets f
     WHERE f.id = $1::uuid
       FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id
      FROM loops.threads s
     WHERE s.id = $2::uuid
       AND ($1::uuid IS NULL OR EXISTS (SELECT 1 FROM fleet))
       FOR NO KEY UPDATE OF s
)
SELECT (SELECT count(*) FROM fleet) AS fleet_locked,
       (SELECT count(*) FROM thread) AS thread_locked
