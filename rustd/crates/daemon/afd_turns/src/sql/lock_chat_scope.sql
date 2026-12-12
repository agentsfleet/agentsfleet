-- Locks the owning fleet (`FOR KEY SHARE`) then its chat thread (`FOR NO KEY UPDATE`)
-- before `Precondition::holds` (`loops.runs FOR SHARE`), enforcing the global
-- `fleet.fleets -> loops.threads -> loops.runs` lock DAG on guarded turn admission.
--
-- $1 fleet_id · $2 workspace_id
WITH fleet AS MATERIALIZED (
    SELECT f.id
      FROM fleet.fleets f
     WHERE f.id = $1::uuid
       AND f.workspace_id = $2::uuid
       FOR KEY SHARE OF f
), thread AS MATERIALIZED (
    SELECT s.id
      FROM fleet f
      JOIN loops.threads s
        ON s.id = f.id
       AND s.fleet_id = f.id
       FOR NO KEY UPDATE OF s
)
SELECT (SELECT count(*) FROM fleet) AS fleet_locked,
       (SELECT count(*) FROM thread) AS thread_locked
