WITH held_lane AS MATERIALIZED (
  SELECT s.fleet_id FROM loops.threads s
  WHERE s.id = $4 AND s.fleet_id = $1 AND s.fencing_token = $3
  FOR NO KEY UPDATE OF s
), turn AS (
  SELECT a.id FROM loops.active_turns a JOIN held_lane s ON s.fleet_id = a.fleet_id
  WHERE a.id = $2 AND a.run_fence = $3
  FOR UPDATE OF a
)
SELECT EXISTS (SELECT 1 FROM turn)
