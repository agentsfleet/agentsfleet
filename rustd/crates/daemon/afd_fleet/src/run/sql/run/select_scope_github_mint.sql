-- Scope admission for a background durable-task GitHub read without a live run:
-- resolves the workspace's owning tenant, whether the fleet restricts the
-- provider in the vault namespace, and the tenant's held external accounts.
--
-- $1 workspace · $2 fleet · $3 vault namespace · $4 provider
SELECT w.tenant_id,
       EXISTS (
           SELECT 1
             FROM fleet.access_restrictions r
            WHERE r.fleet_id = $2
              AND r.resource_namespace = $3
              AND r.resource_name = $4
       ) AS restricted,
       COALESCE(
           ARRAY(
               SELECT ac.external_account_id
                 FROM app.connections ac
                WHERE ac.tenant_id = w.tenant_id
                  AND ac.provider = $4
           ),
           ARRAY[]::text[]
       ) AS held_accounts
  FROM identity.workspaces w
 WHERE w.id = $1
