INSERT INTO thread.timers (
    id, timer_type, prompt, fire_at, cancel_condition,
    exact_timing, fired_count, daemon, created_at, updated_at
)
VALUES (
    $1, $2, '', $3, $4,
    true, 0, true, now(), now()
)
ON CONFLICT (timer_type)
    WHERE workspace_id IS NULL AND cancelled_at IS NULL AND fired_at IS NULL
DO UPDATE SET
    fire_at = LEAST(thread.timers.fire_at, EXCLUDED.fire_at),
    -- Fence in-flight claims: bumping `fired_count` ensures a concurrent
    -- `stamp_fired` or `reschedule_system_claim` from an older sweep affects
    -- 0 rows rather than clobbering work armed while that sweep was running.
    fired_count = CASE
        WHEN thread.timers.fired_count < 2147483647 THEN thread.timers.fired_count + 1
        ELSE 0
    END,
    updated_at = now()
