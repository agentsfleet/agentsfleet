-- Dashboard totals per fleet, maintained by `fleet.apply_activity_counter_deltas` (`SECURITY DEFINER`)
-- from turn openings and asynchronous billing settlement. The runtime only reads the table directly.
CREATE TABLE fleet.activity_counters (
    fleet_id           UUID PRIMARY KEY REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    event_count        BIGINT NOT NULL,
    budget_used_nanos  BIGINT NOT NULL,
    created_at         TIMESTAMPTZ(3) NOT NULL,
    updated_at         TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

CREATE FUNCTION fleet.apply_activity_counter_deltas(
    p_fleet_ids     UUID[],
    p_event_deltas  BIGINT[],
    p_budget_deltas BIGINT[],
    p_updated_ats   TIMESTAMPTZ(3)[]
) RETURNS VOID
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path TO pg_catalog, fleet
AS $$
BEGIN
    INSERT INTO fleet.activity_counters
        (fleet_id, event_count, budget_used_nanos, created_at, updated_at)
    SELECT f.id, d.event_delta, d.budget_delta, f.created_at, d.latest
      FROM (
          SELECT u.fleet_id,
                 sum(u.event_delta)::bigint AS event_delta,
                 sum(u.budget_delta)::bigint AS budget_delta,
                 max(u.updated_at) AS latest
            FROM unnest(p_fleet_ids, p_event_deltas, p_budget_deltas, p_updated_ats)
                 AS u(fleet_id, event_delta, budget_delta, updated_at)
           GROUP BY u.fleet_id
      ) d
      JOIN fleet.fleets f ON f.id = d.fleet_id
     ORDER BY f.id
    ON CONFLICT (fleet_id) DO UPDATE
       SET event_count = fleet.activity_counters.event_count + EXCLUDED.event_count,
           budget_used_nanos = fleet.activity_counters.budget_used_nanos
                             + EXCLUDED.budget_used_nanos,
           updated_at = GREATEST(fleet.activity_counters.updated_at, EXCLUDED.updated_at);
END;
$$;

REVOKE ALL ON FUNCTION fleet.apply_activity_counter_deltas(UUID[], BIGINT[], BIGINT[], TIMESTAMPTZ(3)[]) FROM PUBLIC;

GRANT SELECT ON fleet.activity_counters TO api_runtime;
