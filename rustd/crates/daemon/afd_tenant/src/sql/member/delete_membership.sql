WITH target AS (
    SELECT role FROM identity.memberships
    WHERE tenant_id = $1 AND user_id = $2
), owners AS (
    SELECT count(*) AS count FROM identity.memberships
    WHERE tenant_id = $1 AND role = $3
), removed AS (
    DELETE FROM identity.memberships
    WHERE tenant_id = $1 AND user_id = $2
      AND (role = $4 OR (role = $3 AND (SELECT count FROM owners) > 1))
    RETURNING 1
)
SELECT t.role,
       EXISTS (SELECT 1 FROM removed) AS deleted
FROM target t
