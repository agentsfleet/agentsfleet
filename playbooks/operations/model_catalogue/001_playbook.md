---
type: how-to
audience: operator
verified: 2026-12-18
executable: false
---

# Model catalogue priming

## What this does

Applies the curated catalogue in `rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json` to one environment.
The seeder writes identities and inference connections to `model.platform_models` and dated prices to `model.platform_model_prices`.
It uses Bun's native Postgres client.

- A connection holds the API, base URL, optional SDK dialect, output token limit, and optional `inputs` list (default `text` and `image`, always including `text` with no repeats).
- An allowlist entry states `inference.inputs` only when it differs from `text` and `image` and records an official provider page in top-level `inputs_source_url`. The seeder validates `inputs_source_url` against the provider's host and never writes it to Postgres.
- Re-priming fills missing connections and keeps saved administrator overrides.
- An apply deletes identities and prices absent from the reviewed snapshot.
- Identity changes, price changes and the catalogue generation commit in one transaction; a refused write rolls back all three.
- A repeated identical apply writes nothing.
- Prices are decimal strings in United States dollars (USD) per million tokens, converted to integer nanodollars without floating-point rounding.
- Each price records its source, verification time, effective interval and conditions.

## Before you begin

1. Get Indy's approval for the named environment and vault reads; development approval does not cover production.
2. Install the repository-pinned Bun version.
3. Sign in to the 1Password command-line interface.
4. Confirm the vault item has `migrator-connection-string`: `planetscale-dev` for development, `planetscale-prod` for production.
5. Check each model's exact context limit against its provider's models API.
   An identity without one is reported as `NOT SEEDED` and left out.
6. Verify any non-default `inference.inputs` list (`text`, `image`, `pdf`, `audio`, `video`) against an official page on the provider's host and record that URL in `inputs_source_url`.
   Omit both `inference.inputs` and `inputs_source_url` for models that accept `text` and `image`.
7. Keep every supplied cache-write rate: unspecified-lifetime, five-minute and one-hour.
8. Confirm [IP allowlisting](../ip_allowlisting/001_playbook.md) is not yet applied to the environment.
   The gate and its verify step connect to PlanetScale directly from the agent's machine, with the `migrator-connection-string`.
   A workstation cannot connect once the restriction applies.

   The founding route already keeps this order, priming the catalogue in founding steps 05 and 08 and applying the allowlist in steps 06 and 09.
   A catalogue change after the restriction has no approved path yet; stop and ask Indy.

## Steps

1. Read the development diff.

   ```bash
   ACTION=diff ENV=dev ALLOW_VAULT_READS=1 ./playbooks/operations/model_catalogue/00_gate.sh
   ```

   ```text
   ✓ [models] <n> curated identities; <n> verified contexts; Ollama pricing unknown
   <n> added; <n> changed; <n> deleted
   ✅ model-catalogue diff complete (env: dev)
   ```

   A `NOT SEEDED` line appears only for an identity whose exact context limit is unproved.

2. After approval, apply the reviewed snapshot, which deletes unlisted identities and price rows.
   On `dev`, `ALLOW_MODEL_CATALOGUE_WRITES=1` is the confirmation, so there is no prompt and an agent can run it.

   ```bash
   ACTION=apply ENV=dev ALLOW_VAULT_READS=1 ALLOW_MODEL_CATALOGUE_WRITES=1 ./playbooks/operations/model_catalogue/00_gate.sh
   ```

   ```text
   ✅ model.platform_models has <n> currently priced row(s) in env: dev
   ✅ model-catalogue apply complete (env: dev)
   ```

3. For production, get separate approval, run both commands with `ENV=prod`, and type `prod` at the prompt.
   🤠 Indy runs it in a terminal and types the word; the gate reads standard input, so never pipe the word in.
   A mismatched confirmation writes nothing.

## Activate a primed model

After applying the catalogue, select the platform default using a provider secret in the administrator workspace. Read the target ID from the environment's administrator item.

Create the named provider secret with the stdin command if it is missing. Then select the model. [Configure inference](../../PRIME.md#configure-inference)

```bash
agentsfleet platform models default use --provider <PROVIDER> --model <MODEL_ID> --workspace <ADMIN_WORKSPACE_ID>
agentsfleet platform models default list
```

The selected provider shows status `Default`. A fleet's chat needs a model with tool support.

## Seed the decision model

A durable task's goal check calls TypeSafe, a decision-only model the snapshot above does not carry.
Catalogue applies keep this row: an apply deletes only rows with no decision revision.
Sync the `typesafe` bag first, and skip this section when `models list` already shows the row.

1. In development, create the decision model from its definition in `deploy/local/bootstrap-decision.ts`, which carries an acceptance-only price:

   ```bash
   bun -e 'import { decisionModel } from "./deploy/local/bootstrap-decision.ts"; console.log(JSON.stringify(decisionModel()))' \
     | agentsfleet platform models create --file - --json
   ```

   The reply includes the new row's `id`:

   ```text
     "id": "<varies>",
   ```

2. In production, 🤠 Indy states the approved TypeSafe rate as `TYPESAFE_PRICES`: a JSON array of price rows shaped like `decision.prices` in `decisionModel()`.
   🦉 The agent creates the row with that rate in place of the acceptance price:

   ```bash
   bun -e 'import { decisionModel } from "./deploy/local/bootstrap-decision.ts"; console.log(JSON.stringify(decisionModel()))' \
     | jq --argjson prices "$TYPESAFE_PRICES" '.decision.prices = $prices' \
     | agentsfleet platform models create --file - --json
   ```

   The reply includes the new row's `id`:

   ```text
     "id": "<varies>",
   ```

3. Read the row back; its `ID` is the runner's `decision_model_id`:

   ```bash
   agentsfleet platform models list
   ```

   ```text
   ID        NAME              PROVIDER  MODEL
   <varies>  Task goal check   typesafe  jev-latest
   ```

## Replace the decision model

The daemon reads a stored decision profile only in the shape its build knows.
After a change removes or renames a profile field, `models list` and `models update` fail on the old row.
A runner that selects that model takes no run: each issue is refused as `profile`, and its stream stays up.

Replace the row without a reset only when the change edits no applied schema slot.
A change that edits an applied slot in place makes `migrate` refuse with `migrate_refused_slot_edited`; tear the development database down instead.

1. Read the selected model from the runner, because `models list` cannot read it.
   `<RUNNER_ID>` is the runner's `ID` in `agentsfleet platform runners list`.

   ```bash
   agentsfleet platform runners show <RUNNER_ID> --json | jq -r '.assigned_policy.decision_model_id'
   ```

   ```text
   <varies>
   ```

   The printed value is `<DECISION_MODEL_ID>`.

2. Write the runner's policy with no decision model:

   ```bash
   agentsfleet platform runners show <RUNNER_ID> --json | jq '.assigned_policy | .decision_model_id = null' > policy.json
   ```

   The command prints nothing.

3. Apply the policy. Runs on this runner start again, without task tools, and the old model is free to delete.

   ```bash
   agentsfleet platform runners update <RUNNER_ID> --policy policy.json --json
   ```

   ```text
     "id": "<varies>",
   ```

4. Delete the old model.

   > **Warning:** Deleting it also deletes its decision revisions and decision prices. Goal-check charges already recorded stay.

   ```bash
   agentsfleet platform models delete <DECISION_MODEL_ID> --json
   ```

   ```text
     "deleted": true
   ```

5. Create the model again with step 1 or 2 of [Seed the decision model](#seed-the-decision-model).
   The reply's `id` is `<NEW_DECISION_MODEL_ID>`.
6. Write the runner's policy with the new model:

   ```bash
   agentsfleet platform runners show <RUNNER_ID> --json | jq --arg id "<NEW_DECISION_MODEL_ID>" '.assigned_policy | .decision_model_id = $id' > policy.json
   ```

   The command prints nothing.

7. Apply the policy, so the runner's task runs use the new model's goal check:

   ```bash
   agentsfleet platform runners update <RUNNER_ID> --policy policy.json --json
   ```

   ```text
     "id": "<varies>",
   ```

## Change connection settings or prices

Change the snapshot in `rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json` and rerun the diff and apply above.
For a one-off administrator override, read the row, edit the JSON and write it back:

```bash
agentsfleet platform models show <MODEL_ROW_ID> --json | jq 'del(.id, .provider, .model_id)' > model.json
agentsfleet platform models update <MODEL_ROW_ID> --file model.json
```

Provider and model identity stay locked, so `update` refuses a file that still names `id`, `provider` or `model_id`. An update that omits `inference` keeps the existing connection, and it adds no credential.

## Verify it works

1. Confirm the apply printed the `currently priced row(s)` line from `03_verify.sh`.
   It needs at least one identity with a current base price.
2. Rerun the step 1 diff.

   ```text
   0 added; 0 changed; 0 deleted
   ```

Unchanged applies keep identifiers, timestamps and the catalogue generation.

## Common problems

| Symptom | Cause | Action |
|---|---|---|
| Exit 2 before any step | Missing or invalid `ACTION`, `ENV` or write approval | Name one environment and get its approval |
| Confirmation refused | Typed name differs from the target | Rerun against the intended environment |
| `missing 1Password field` | The vault item lacks the connection string | Repair the vault item |
| `NOT SEEDED` | No exact provider context evidence | Read the provider models API; never infer from marketing shorthand |
| Refresh failed | Invalid data, unavailable database or refused write | Check input and database health, then rerun the diff |
| `0 currently priced rows` | Priming failed or no proved identity has a current price | Repair the snapshot and rerun the apply |
| `models list` fails, and no run starts on a runner that selects the decision model | The stored decision profile carries a field this build does not read | [Replace the decision model](#replace-the-decision-model) |
| `models delete` refuses the decision model as in use | A runner still selects it | Clear the runner's `decision_model_id` first, as in [Replace the decision model](#replace-the-decision-model) |

The seeder does not retry.
A failed transaction keeps the prior catalogue and generation.
Failure output carries no credentials, and the database URL stays out of process arguments.

## Remove or undo

Correct the snapshot and run a newly approved apply.
This playbook never drops a database.

## Related pages

- [Schema layout](../../../docs/architecture/postgres_schemas.md)
- [Catalogue implementation and open decisions](../../../docs/v2/done/M229_001_P1_API_DOCS_INFRA_POSTGRES_SCHEMA_CLEAN_SLATE.md)
- [Model catalogue issue](https://github.com/agentsfleet/agentsfleet/issues/771)
