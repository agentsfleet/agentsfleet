WITH owner AS (
    SELECT id FROM fleet.fleets WHERE id = $3 AND workspace_id = $4
), revoked AS (
    UPDATE connector.integration_grants g
    SET status = $1, revoked_at = now(), updated_at = now()
    FROM owner o
    WHERE g.id = $2
      AND g.fleet_id = o.id
      AND g.status != $1
    RETURNING g.id
)
SELECT EXISTS (SELECT 1 FROM owner) AS fleet_exists,
       EXISTS (SELECT 1 FROM revoked) AS revoked
