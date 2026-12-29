---
type: how-to
audience: operator
verified: 2026-12-13
executable: false
---

# Tear down a PlanetScale database

## What this does

> **Warning:** this permanently drops every user schema and every `public` table in one PlanetScale database.

`teardown.sql` finds user schemas from the catalog and skips PostgreSQL system and `pscale%` schemas.
Application roles survive, because dropping a schema does not drop roles.

The teardown runs SQL only, so it leaves the checkpoint bucket alone.
Files stay there that no database row or key can open again, and an operator removes them by hand.
Each run targets `ENV=dev` or `ENV=prod`; the gate refuses `all`.

On `dev`, 🦉 the agent runs the gate once 🤠 Indy approves the target.
On `prod`, 🤠 Indy runs the gate and types the confirmation; 🦉 the agent runs the other steps and verifies.
Never use a production teardown in a routine deployment.

## Before you begin

1. Stop traffic and every writer in the selected environment.
   The daemon is the only writer: run `flyctl machine list --app agentsfleetd-<ENV>`, then stop every machine it lists with `flyctl machine stop <ID> [<ID> …] --app agentsfleetd-<ENV>`; production runs three.
   It has no public service, so nothing starts them again before the deploy.
2. Confirm Docker and a signed-in 1Password Command-Line Interface (CLI).
3. Confirm item `planetscale-<ENV>` has `migrator-connection-string`, in the vault `VAULT_DEV` or `VAULT_PROD` names.
4. Get 🤠 Indy's approval for the target; production approval is separate from development.

## Steps

1. Run the gate; use `ENV=prod` for production.

   ```bash
   ALLOW_VAULT_READS=1 ALLOW_DATABASE_TEARDOWN=1 ENV=dev \
     ./playbooks/operations/teardown/database/00_gate.sh
   ```

   The gate checks the credential, runs `teardown.sql`, and verifies.
   It runs `psql` in `pgvector/pgvector:1.0.0-pg19` with `PGSSLROOTCERT=system` (mounting the host root CA bundle) and passes the URL by environment name, never in process arguments.

   On `dev`, `ALLOW_DATABASE_TEARDOWN=1` is the confirmation, so there is no prompt and an agent can run it.
   On `prod`, 🤠 Indy types `PRODUCTION` at the gate's prompt in a terminal.
   The gate reads standard input, so never pipe the word in.

   ```text
   ✅ DEVELOPMENT teardown completed successfully
   ✅ section 2 passed - all teardowns completed
   ✅ database-teardown complete (env: dev)
   ```

2. Set the repository variable `DEV_RUNNER_READY` or `PROD_RUNNER_READY` to `false` before the next deployment starts.
   Every push to `main` starts `deploy-dev.yml`, so the merge that needed the wipe is enough to deploy.
   A runner deployed onto the empty database keeps its old token, and the daemon refuses it with `UZ-RUN-001`.
3. Keep traffic stopped until the environment is rebuilt and its migrations are green.
   - The deploy leaves the stopped machines stopped, and its verify job starts them.
   - Verify then fails at the `approval-signing` sync until priming mints the `platform-priming` key; rerun that job once priming is done.
4. Continue with founding step 04 (development) or 07 (production).
   Founding step 05 (development) or 08 (production) sets the variable back to `true` after storing the new token.
5. After migrations, load the [models](../../models/001_playbook.md) and the [apps](../../apps/001_playbook.md) again, because the teardown emptied both lists.
   A fleet needs a model, and nobody can connect an app that is not listed.

## Verify it works

The gate's verification prints a summary.

```text
User schemas: 0
User tables: 0
Public schema tables: 0
App roles: N
```

The verifier requires a nonzero application role count and no remaining user schemas or tables.
It ignores the PostgreSQL and provider objects excluded by `teardown.sql`.
A failed connection, query or unreadable result stops the gate.

Running migrations again restores grants on the recreated schemas.
