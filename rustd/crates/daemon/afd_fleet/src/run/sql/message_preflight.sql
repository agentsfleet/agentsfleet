-- Single-round-trip read-only message preflight fold over one consistent MVCC snapshot:
--   1. `fleet.access_restrictions` (whether `(namespace, grant_key)` is restricted)
--   2. `vault.tenant_secrets` (gated by `$6`: whether proactive connection exists with `meta_kind = $9`)
--   3. `vault.secrets` (`key_name` only for `meta_kind = $7`; zero encrypted payload columns)
--   4. `app.mcp_servers` + `app.catalog` + `EXISTS(vault.tenant_secrets)` (enabled org MCP servers)
--
-- $1 fleet_id · $2 resource_namespace · $3 resource_name ·
-- $4 tenant_id · $5 workspace_id · $6 check_connection ·
-- $7 custom_secret meta_kind · $8 mcp_token meta_kind · $9 connection meta_kind ·
-- $10..$13 row_kind discriminators (restricted, connected, workspace_secret, mcp_server)
WITH preflight AS (
    SELECT
        $10::text AS row_kind,
        NULL::text AS sort_key,
        NULL::text AS key_name,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app
    FROM fleet.access_restrictions AS restriction
    WHERE restriction.fleet_id = $1
      AND restriction.resource_namespace = $2
      AND restriction.resource_name = $3

    UNION ALL

    SELECT
        $11::text AS row_kind,
        NULL::text AS sort_key,
        NULL::text AS key_name,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app
    FROM vault.tenant_secrets AS conn
    WHERE $6::boolean
      AND conn.tenant_id = $4
      AND conn.key_name = $3
      AND conn.meta_kind = $9

    UNION ALL

    SELECT
        $12::text AS row_kind,
        secret.key_name AS sort_key,
        secret.key_name,
        NULL::text AS slug,
        NULL::text AS display_name,
        NULL::text AS endpoint_url,
        NULL::text AS auth_kind,
        NULL::text AS secret_name,
        NULL::text AS auth_header,
        NULL::jsonb AS app
    FROM vault.secrets AS secret
    WHERE secret.workspace_id = $5
      AND secret.meta_kind = $7

    UNION ALL

    SELECT
        $13::text AS row_kind,
        server.name AS sort_key,
        NULL::text AS key_name,
        server.name AS slug,
        server.display_name,
        server.endpoint_url,
        server.auth_kind,
        server.secret_name,
        server.auth_header,
        app.manifest AS app
    FROM app.mcp_servers AS server
    LEFT JOIN app.catalog AS app
      ON app.provider = server.secret_name AND app.manifest ? 'resource'
    WHERE server.tenant_id = $4
      AND server.enabled = TRUE
      AND (
          server.secret_name IS NULL
          OR EXISTS (
              SELECT 1
              FROM vault.tenant_secrets AS credential
              WHERE credential.tenant_id = server.tenant_id
                AND credential.key_name = server.secret_name
                AND (
                    credential.meta_kind = $8
                    OR (credential.meta_kind = $9 AND app.provider IS NOT NULL)
                )
          )
      )
)
SELECT
    row_kind,
    key_name,
    slug,
    display_name,
    endpoint_url,
    auth_kind,
    secret_name,
    auth_header,
    app
FROM preflight
ORDER BY
    row_kind ASC,
    sort_key ASC NULLS LAST
