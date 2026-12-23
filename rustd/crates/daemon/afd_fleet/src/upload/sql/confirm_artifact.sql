UPDATE fleet.artifacts f
SET stored_at = COALESCE(f.stored_at, now()), updated_at = now()
FROM loops.runs r JOIN loops.threads t ON t.active_run_id = r.id AND t.id = r.thread_id
WHERE f.id = $1 AND r.id = f.run_id AND r.fencing_token = f.run_fence
  AND t.fencing_token = f.run_fence AND r.settled_at IS NULL AND r.cancel_requested_at IS NULL
