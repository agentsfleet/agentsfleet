-- Locks a single `exec.lanes` row by primary key (`FOR NO KEY UPDATE`).
SELECT id
  FROM exec.lanes
 WHERE id = $1::uuid
   FOR NO KEY UPDATE
