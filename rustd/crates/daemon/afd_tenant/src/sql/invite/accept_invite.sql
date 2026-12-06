WITH locked AS MATERIALIZED (
    SELECT id, tenant_id, email, role, expires_at, created_at, accepted_by_user_id,
           resolved_at, email_status, email_sent_at
    FROM identity.invites
    WHERE id = $1
    FOR UPDATE
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS locked_at FROM locked
), joined AS (
    INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at)
    SELECT $2, locked.tenant_id, $3, locked.role, now()
    FROM locked CROSS JOIN clock
    WHERE locked.accepted_by_user_id IS NULL
      AND locked.resolved_at IS NULL
      AND locked.expires_at > clock.locked_at
      AND locked.email = $4
      AND locked.role IN ($5, $6)
    ON CONFLICT (tenant_id, user_id) DO NOTHING
), marked AS (
    UPDATE identity.invites i
    SET resolved_at = now(), accepted_by_user_id = $3, updated_at = now()
    FROM locked CROSS JOIN clock
    WHERE i.id = locked.id
      AND locked.accepted_by_user_id IS NULL
      AND locked.resolved_at IS NULL
      AND locked.expires_at > clock.locked_at
      AND locked.email = $4
      AND locked.role IN ($5, $6)
      AND i.resolved_at IS NULL
    RETURNING i.id
)
SELECT locked.id AS id, locked.tenant_id AS tenant_id, locked.email, locked.role,
       locked.expires_at, locked.created_at,
       locked.accepted_by_user_id AS accepted_by_user_id, locked.resolved_at,
       locked.email_status, locked.email_sent_at, clock.locked_at,
       EXISTS (SELECT 1 FROM marked) AS joined_now,
       CASE WHEN EXISTS (SELECT 1 FROM marked) THEN
           ARRAY(
               SELECT w.id FROM identity.workspaces w
               WHERE w.tenant_id = locked.tenant_id
               ORDER BY w.created_at, w.id
           )
       ELSE '{}'::uuid[]
       END AS workspaces
FROM locked CROSS JOIN clock
