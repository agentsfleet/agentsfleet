-- Single-round-trip read-only delivery metadata fold over one consistent MVCC snapshot:
--   1. `fleet.access_restrictions` (per-fleet vault/mcp opt-outs)
--   2. `fleet.repositories` (configured checkout repositories, ordered by `created_at, id`)
--   3. `app.mcp_servers` + `app.catalog` + `EXISTS(vault.tenant_secrets)` (enabled org MCP servers)
--   4. `vault.secrets` (`key_name`, `meta_kind`, `meta_host` projections only; zero encrypted payload columns)
--   5. `vault.tenant_secrets` (`key_name` only for `meta_kind = $5`, gated by `$6` for same-pool safety)
--
-- $1 fleet_id · $2 tenant_id · $3 workspace_id ·
-- $4 mcp_token meta_kind · $5 connection meta_kind · $6 include_tenant_connections ·
-- $7..$11 row_kind discriminators (restriction, repository, mcp_server, workspace_secret, tenant_connection)
WITH metadata AS (
    SELECT
        $7::text AS row_kind,
        NULL::timestamptz(3) AS sort_at,
        NULL::uuid AS sort_id,
        r.resource_namespace AS sort_key_a,
        r.resource_name AS sort_key_b,
        r.resource_namespace,
        r.resource_name,
        NULL::text AS provider,
        NULL::text AS repository,
        NULL::text AS base_branch,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app,
        NULL::text AS key_name,
        NULL::text AS meta_kind,
        NULL::text AS meta_host
    FROM fleet.access_restrictions AS r
    WHERE r.fleet_id = $1

    UNION ALL

    SELECT
        $8::text AS row_kind,
        repo.created_at AS sort_at,
        repo.id AS sort_id,
        NULL::text AS sort_key_a,
        NULL::text AS sort_key_b,
        NULL::text AS resource_namespace,
        NULL::text AS resource_name,
        repo.provider,
        repo.repository,
        repo.base_branch,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app,
        NULL::text AS key_name,
        NULL::text AS meta_kind,
        NULL::text AS meta_host
    FROM fleet.repositories AS repo
    WHERE repo.fleet_id = $1

    UNION ALL

    SELECT
        $9::text AS row_kind,
        NULL::timestamptz(3) AS sort_at,
        NULL::uuid AS sort_id,
        server.name AS sort_key_a,
        NULL::text AS sort_key_b,
        NULL::text AS resource_namespace,
        NULL::text AS resource_name,
        NULL::text AS provider,
        NULL::text AS repository,
        NULL::text AS base_branch,
        server.name AS slug,
        server.display_name,
        server.endpoint_url,
        server.auth_kind,
        server.secret_name,
        server.auth_header,
        app.manifest AS app,
        NULL::text AS key_name,
        NULL::text AS meta_kind,
        NULL::text AS meta_host
    FROM app.mcp_servers AS server
    LEFT JOIN app.catalog AS app
      ON app.provider = server.secret_name AND app.manifest ? 'resource'
    WHERE server.tenant_id = $2
      AND server.enabled = TRUE
      AND (
          server.secret_name IS NULL
          OR EXISTS (
              SELECT 1
              FROM vault.tenant_secrets AS credential
              WHERE credential.tenant_id = server.tenant_id
                AND credential.key_name = server.secret_name
                AND (
                    credential.meta_kind = $4
                    OR (credential.meta_kind = $5 AND app.provider IS NOT NULL)
                )
          )
      )

    UNION ALL

    SELECT
        $10::text AS row_kind,
        NULL::timestamptz(3) AS sort_at,
        NULL::uuid AS sort_id,
        secret.key_name AS sort_key_a,
        NULL::text AS sort_key_b,
        NULL::text AS resource_namespace,
        NULL::text AS resource_name,
        NULL::text AS provider,
        NULL::text AS repository,
        NULL::text AS base_branch,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app,
        secret.key_name,
        secret.meta_kind,
        secret.meta_host
    FROM vault.secrets AS secret
    WHERE secret.workspace_id = $3

    UNION ALL

    SELECT
        $11::text AS row_kind,
        NULL::timestamptz(3) AS sort_at,
        NULL::uuid AS sort_id,
        tenant_secret.key_name AS sort_key_a,
        NULL::text AS sort_key_b,
        NULL::text AS resource_namespace,
        NULL::text AS resource_name,
        NULL::text AS provider,
        NULL::text AS repository,
        NULL::text AS base_branch,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app,
        tenant_secret.key_name,
        NULL::text AS meta_kind,
        NULL::text AS meta_host
    FROM vault.tenant_secrets AS tenant_secret
    WHERE $6::boolean
      AND tenant_secret.tenant_id = $2
      AND tenant_secret.meta_kind = $5
)
SELECT
    row_kind,
    resource_namespace,
    resource_name,
    provider,
    repository,
    base_branch,
    slug,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header,
    app,
    key_name,
    meta_kind,
    meta_host
FROM metadata
ORDER BY
    row_kind ASC,
    sort_at ASC NULLS LAST,
    sort_id ASC NULLS LAST,
    sort_key_a ASC NULLS LAST,
    sort_key_b ASC NULLS LAST
