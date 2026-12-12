DELETE FROM runner.parks
WHERE runner_id = $1
  AND ($4::boolean OR updated_at <= statement_timestamp() - $3::interval)
  AND NOT (thread_id = ANY($2))
