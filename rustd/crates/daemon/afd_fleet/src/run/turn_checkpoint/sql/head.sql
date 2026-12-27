WITH locked AS MATERIALIZED (
    SELECT head_checkpoint_id
    FROM runner.checkpoint_heads
    WHERE turn_id = $1
    FOR NO KEY UPDATE
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.head_checkpoint_id, c.checked_at
FROM clock c
LEFT JOIN locked l ON true
