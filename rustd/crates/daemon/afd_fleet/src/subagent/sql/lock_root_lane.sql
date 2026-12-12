-- Locks a single `loops.threads` row by primary key (`FOR NO KEY UPDATE`).
SELECT id
  FROM loops.threads
 WHERE id = $1::uuid
   FOR NO KEY UPDATE
