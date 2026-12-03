UPDATE runner.checkpoint_objects
SET reclaim_after_at = $3::timestamptz + make_interval(secs => $2), updated_at = now()
-- Only a deadline that moves is written: a transfer repeated under one pin rewrites nothing.
WHERE id = ANY($1) AND reclaim_after_at < $3::timestamptz + make_interval(secs => $2)
