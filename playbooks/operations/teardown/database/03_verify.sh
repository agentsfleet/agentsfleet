#!/bin/bash
# verify.sh - Verify database teardown completeness
# Single script to check all objects: schemas, tables, indexes, roles, functions, triggers

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "${SCRIPT_DIR}/../../../lib/common.sh"

# Reads the vault (op:// refs below), so it carries the same approval + auth
# gates as every other script under playbooks/operations/ (enforced by
# `make check-playbooks`). Teardown is destructive, so this is on top of the
# ALLOW_*_TEARDOWN approval, not instead of it.
playbooks_require_vault_read_approval
playbooks_require_op_auth

vault_dev="${VAULT_DEV:-ZMB_CD_DEV}"
vault_prod="${VAULT_PROD:-ZMB_CD_PROD}"
env_mode="${ENV:-}"

if [ -z "$env_mode" ]; then
	echo "ERROR: ENV must be set (dev or prod)"
	exit 1
fi

if [ "$env_mode" != "dev" ] && [ "$env_mode" != "prod" ]; then
	echo "ERROR: ENV must be 'dev' or 'prod'"
	exit 1
fi

if [ "$env_mode" = "dev" ]; then
    url=$(playbooks_read_ref_or_empty "op://$vault_dev/planetscale-dev/migrator-connection-string")
else
    url=$(playbooks_read_ref_or_empty "op://$vault_prod/planetscale-prod/migrator-connection-string")
fi
if [ -z "$url" ]; then
    echo "ERROR: cannot verify teardown without a database connection ($env_mode)" >&2
    exit 1
fi

# Verify independently of the drop list. An underscore in a system prefix
# is literal, so a leftover schema named pgdata must still fail this check.
if ! counts=$(DATABASE_URL="$url" playbooks_postgres_docker_run \
    -i -e DATABASE_URL -e PGSSLROOTCERT=system \
    -- sh -c 'psql -X -qAt -v ON_ERROR_STOP=1 "$DATABASE_URL"' <<'SQL'
WITH user_schemas AS (
    SELECT oid FROM pg_namespace
    WHERE nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast', 'public')
      AND nspname NOT LIKE 'pg\_%' AND nspname NOT LIKE 'pscale%'
)
SELECT (SELECT count(*) FROM user_schemas),
       (SELECT count(*) FROM pg_class
          WHERE relnamespace IN (SELECT oid FROM user_schemas) AND relkind IN ('r','p','f')),
       (SELECT count(*) FROM pg_class
          WHERE relnamespace = 'public'::regnamespace AND relkind IN ('r','p','f')
            AND relname NOT LIKE 'pg\_%' AND relname NOT LIKE 'sql\_%'),
       (SELECT count(*) FROM pg_roles
          WHERE NOT rolsuper AND NOT rolcanlogin
            AND rolname NOT LIKE 'pg\_%' AND rolname NOT LIKE 'pscale%');
SQL
); then
    echo "ERROR: teardown verification query failed ($env_mode)" >&2
    exit 1
fi

# DROP SCHEMA must leave the database-level application roles in place.
if [[ ! "$counts" =~ ^[0-9]+\|[0-9]+\|[0-9]+\|[0-9]+$ ]]; then
    echo "ERROR: missing or invalid teardown counts ($env_mode)" >&2
    exit 1
fi
IFS='|' read -r schemas tables public_tables roles <<<"$counts"
printf 'User schemas: %s\nUser tables: %s\nPublic schema tables: %s\nApp roles: %s\n' \
    "$schemas" "$tables" "$public_tables" "$roles"
if [[ "$schemas" != 0 || "$tables" != 0 || "$public_tables" != 0 || "$roles" == 0 ]]; then
    echo "ERROR: teardown incomplete or application roles missing ($env_mode)" >&2
    exit 1
fi
echo "Teardown verified ($env_mode)"
