-- Dashboard totals per fleet, maintained by `fleet.apply_activity_counter_deltas` (`SECURITY DEFINER`)
-- from turn openings and direct synchronous billing settlement. The runtime only reads the table directly.
CREATE TABLE fleet.activity_counters (
    fleet_id           UUID PRIMARY KEY REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    event_count        BIGINT NOT NULL,
    budget_used_nanos  BIGINT NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    updated_at         TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

-- Updates existing rows first (`ORDER BY fleet_id`, taking zero FK lock on `fleet.fleets`) and
-- inserts only missing rows, skipping any fleet deleted concurrently (`foreign_key_violation`)
-- so concurrent fleet deletes never AB-BA deadlock or abort billing settlement.
CREATE FUNCTION fleet.apply_activity_counter_deltas(
    p_fleet_ids     UUID[],
    p_event_deltas  BIGINT[],
    p_budget_deltas BIGINT[],
    p_updated_ats   TIMESTAMPTZ(3)[]
) RETURNS VOID
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, fleet
AS $$
DECLARE
    v_missing RECORD;
BEGIN
    FOR v_missing IN
        WITH grouped AS MATERIALIZED (
            SELECT u.fleet_id,
                   sum(u.event_delta)::bigint AS event_delta,
                   sum(u.budget_delta)::bigint AS budget_delta,
                   max(u.updated_at) AS latest
              FROM unnest(p_fleet_ids, p_event_deltas, p_budget_deltas, p_updated_ats)
                   AS u(fleet_id, event_delta, budget_delta, updated_at)
             GROUP BY u.fleet_id
        ), locked AS (
            SELECT c.fleet_id
              FROM fleet.activity_counters c
              JOIN grouped g ON g.fleet_id = c.fleet_id
             ORDER BY c.fleet_id
             FOR NO KEY UPDATE OF c
        ), updated AS (
            UPDATE fleet.activity_counters c
               SET event_count = c.event_count + g.event_delta,
                   budget_used_nanos = c.budget_used_nanos + g.budget_delta,
                   updated_at = GREATEST(c.updated_at, g.latest)
              FROM grouped g
              JOIN locked l ON l.fleet_id = g.fleet_id
             WHERE c.fleet_id = g.fleet_id
             RETURNING c.fleet_id
        )
        SELECT f.id AS fleet_id, g.event_delta, g.budget_delta, f.created_at, g.latest
          FROM grouped g
          JOIN fleet.fleets f ON f.id = g.fleet_id
         WHERE NOT EXISTS (SELECT 1 FROM updated u WHERE u.fleet_id = g.fleet_id)
         ORDER BY f.id
    LOOP
        BEGIN
            INSERT INTO fleet.activity_counters
                (fleet_id, event_count, budget_used_nanos, created_at, updated_at)
            VALUES (
                v_missing.fleet_id,
                v_missing.event_delta,
                v_missing.budget_delta,
                v_missing.created_at,
                v_missing.latest
            )
            ON CONFLICT (fleet_id) DO UPDATE
               SET event_count = fleet.activity_counters.event_count + EXCLUDED.event_count,
                   budget_used_nanos = fleet.activity_counters.budget_used_nanos
                                     + EXCLUDED.budget_used_nanos,
                   updated_at = GREATEST(fleet.activity_counters.updated_at, EXCLUDED.updated_at);
        EXCEPTION WHEN foreign_key_violation THEN
            -- Fleet was concurrently deleted between SELECT and INSERT; money outlives deletion.
            NULL;
        END;
    END LOOP;
END;
$$;

REVOKE ALL ON FUNCTION fleet.apply_activity_counter_deltas(UUID[], BIGINT[], BIGINT[], TIMESTAMPTZ(3)[]) FROM PUBLIC;

GRANT SELECT ON fleet.activity_counters TO api_runtime;
