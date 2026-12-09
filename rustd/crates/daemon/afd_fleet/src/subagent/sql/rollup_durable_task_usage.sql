-- Rolls child subagent `model_nanos` (`$2`) into the owning root durable task `$1`.
-- A task carries no model-spend limit; the payer's wallet is the only bound on paid spend.
UPDATE fleet.durable_tasks
   SET used_model_nanos = used_model_nanos + GREATEST($2::bigint, 0),
       updated_at = now()
 WHERE id = $1::uuid
