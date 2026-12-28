-- Single-round-trip read-only scrubber metadata fold over one consistent MVCC snapshot:
--   1. `vault.secrets` (`key_name` only for `meta_kind = $3`; zero encrypted payload columns)
--   2. `app.mcp_servers` + `app.catalog` + `EXISTS(vault.tenant_secrets)` (enabled org MCP servers)
--
-- $1 workspace_id · $2 tenant_id · $3 custom_secret meta_kind ·
-- $4 mcp_token meta_kind · $5 connection meta_kind ·
-- $6..$7 row_kind discriminators (workspace_secret, mcp_server)
WITH metadata AS (
    SELECT
        $6::text AS row_kind,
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
    WHERE secret.workspace_id = $1
      AND secret.meta_kind = $3

    UNION ALL

    SELECT
        $7::text AS row_kind,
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
FROM metadata
ORDER BY
    row_kind ASC,
    sort_key ASC NULLS LAST
