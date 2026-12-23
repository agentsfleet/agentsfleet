-- Earliest maintenance deadline across turn checkpoints, task retention, orphan bases/objects,
-- and remote storage purges; returns NULL when no checkpoint maintenance work exists.
-- $1 storage_configured (bool) · $2 turn_retention_seconds (int) · $3 orphan_seconds (int)
SELECT EXTRACT(EPOCH FROM (
    LEAST(
        (SELECT MIN(
            GREATEST(
                a.settled_at + make_interval(secs => $2),
                COALESCE((
                    SELECT MAX(LEAST(pin.expires_at, pin.operation_expires_at))
                    FROM runner.checkpoints p
                    JOIN runner.checkpoint_pins pin ON pin.checkpoint_id = p.id
                    WHERE p.turn_id = h.turn_id
                      AND pin.released_at IS NULL
                      AND pin.expires_at > statement_timestamp()
                      AND pin.operation_expires_at > statement_timestamp()
                ), a.settled_at + make_interval(secs => $2))
            )
        )
         FROM runner.checkpoint_heads h
         JOIN loops.done_turns a ON a.id = h.turn_id
         WHERE a.settled_at IS NOT NULL),
        (SELECT MIN(
            GREATEST(
                CASE
                  WHEN p.abandoned_at IS NOT NULL THEN statement_timestamp()
                  ELSE p.expires_at
                END,
                COALESCE((
                    SELECT MAX(LEAST(pin.expires_at, pin.operation_expires_at))
                    FROM runner.checkpoint_pins pin
                    WHERE pin.checkpoint_id = p.id
                      AND pin.released_at IS NULL
                      AND pin.expires_at > statement_timestamp()
                      AND pin.operation_expires_at > statement_timestamp()
                ), '-infinity'::timestamptz)
            )
        )
         FROM runner.checkpoint_heads h
         JOIN runner.checkpoints p ON p.turn_id = h.turn_id
         WHERE p.ready_at IS NULL),
        CASE WHEN $1 THEN (
            SELECT MIN(checkpoint_cleanup_at)
            FROM fleet.tasks
            WHERE checkpoint_cleanup_at IS NOT NULL
        ) END,
        CASE WHEN $1 THEN (
            SELECT MIN(b.updated_at + make_interval(secs => $3))
            FROM runner.checkpoint_bases b
            WHERE NOT EXISTS (
                SELECT 1 FROM runner.checkpoints c WHERE c.checkpoint_base_id = b.id
            )
        ) END,
        CASE WHEN $1 THEN (
            SELECT MIN(GREATEST(o.updated_at + make_interval(secs => $3), o.reclaim_after_at))
            FROM runner.checkpoint_objects o
            WHERE o.tombstoned_at IS NULL
              AND NOT EXISTS (
                  SELECT 1 FROM runner.checkpoint_object_refs r WHERE r.checkpoint_object_id = o.id
              )
        ) END,
        CASE WHEN $1 THEN (
            SELECT MIN(expires_at)
            FROM fleet.artifacts
            WHERE stored_at IS NULL AND bucket_reference IS NOT NULL
        ) END,
        CASE WHEN $1 THEN (
            SELECT MIN(next_attempt_at)
            FROM runner.checkpoint_purges
        ) END
    ) - statement_timestamp()
))::double precision
