---
type: how-to
audience: operator
verified: 2026-12-24
executable: false
---

# Change the models and their prices

## What this does

The [model list](../../../rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json) holds every model a fleet can use, with its prices.
One command writes the list to the database, and the running daemon reads it from there, with no build and no deploy.

- The diff prints every added, changed and deleted model, with its old and new rates.
- An apply writes models and prices in one transaction. A refused write changes nothing.
- An apply deletes each model and price the list lacks, except decision models.
- An apply keeps the connection settings an administrator saved, and fills in missing ones.
- A repeated apply writes nothing.

## Before you begin

1. Get Indy's approval for the environment, the vault reads and the writes. Approval for development does not cover production.
2. Sign in to the 1Password command-line interface.
3. Run `bun install --frozen-lockfile` from the repository root. Run every command below from there too.
4. Confirm [IP allowlisting](../ip_allowlisting/001_playbook.md) is not yet applied to the environment. The command connects to the database from your machine, so if it is, stop and ask Indy.

## Steps

### Write the list

1. Read what would change, and show Indy the old and new rates.

   ```bash
   ENV=dev ACTION=diff ALLOW_VAULT_READS=1 ./playbooks/operations/models/00_gate.sh
   ```
   ```text
   Each price is old → new, in dollars per million tokens.
     ~ <PROVIDER>/<MODEL>
         prompts over 0 tokens from <DATE>: input 2 → 3, output 10 → 12
   0 added; 1 changed; 0 deleted
   ✓ nothing written
   ✅ models diff complete (env: dev)
   ```

2. Write it once Indy approves those rates. The command prints the diff again first.

   ```bash
   ENV=dev ACTION=apply ALLOW_VAULT_READS=1 ALLOW_MODEL_WRITES=1 ./playbooks/operations/models/00_gate.sh
   ```
   ```text
   <varies>
   ✓ published
   ✅ models apply complete (env: dev)
   ```

For production, get separate approval and run both commands with `ENV=prod`. Indy types `prod` when the second one asks; never pipe the word in.

### Change a price

Edit the model's `prices` in the list, then [write the list](#write-the-list).
Rates are United States dollars (USD) per million tokens. Each price links to the provider's own site and says when you checked it.

The daemon charges nothing for tokens that no price covers, so the command refuses a list that leaves a hole:

- The first price is already in force and covers every prompt, with `prompt_tokens_above` at `0`. To change a rate later, end the current price and add the next one.
- Each prompt size runs from date to date with no gap and no overlap.
- The last price for each size has no end date and no zero rate. A free offer needs an end date, and a paid price from that date on.

Keep every cache-write rate the provider publishes: with no stated lifetime, for five minutes and for one hour.

To check an edited list without a database, run `make check-models`.

### Add a model

1. Copy an entry in the list and change its values.
2. Record the exact context limit in `context`, with a link to the provider's models API. If nobody can prove it, set `context` to `null` and say why in `context_unverified_reason`. The command then prints `NOT SEEDED` and leaves the model out.
3. If the provider refuses a prompt before the window is full, record its longest prompt in `context.max_input_tokens`. An apply does not write this field yet, because the daemon has nowhere to keep it.
4. Record the most tokens one reply may hold in `inference.max_output_tokens`. Link to the provider's own page in `max_output_source_url`, and say when you read it in `max_output_verified_at`. If that page does not settle the number, link to OpenRouter's listing, take the lower number and say why in `max_output_unverified_reason`.
5. If the model reads anything but `text` and `image`, list what it reads in `inference.inputs`, and link to the provider's own page in `inputs_source_url`.
6. For a new provider, add its site to `PROVIDER_SITES` in [`catalogue.ts`](./catalogue.ts).
7. [Write the list](#write-the-list).

An apply never changes the output limit of a model the database already holds, because it keeps the saved connection. To raise or lower one, [change that model by hand](#change-one-model-by-hand).

### Change one model by hand

An administrator can change one model without the list. Read the row, edit the JSON and write it back:

```bash
agentsfleet platform models show <MODEL_ROW_ID> --json | jq 'del(.id, .provider, .model_id)' > model.json
agentsfleet platform models update <MODEL_ROW_ID> --file model.json
```
```text
ID  ·  <MODEL_ROW_ID>
```

`<MODEL_ROW_ID>` is the `ID` in `agentsfleet platform models list`.
`update` refuses a file that still names `id`, `provider` or `model_id`, and it keeps the connection when the file omits `inference`.
The next apply keeps that connection and puts the list's prices back.

### Choose the default model

Save the provider's key in the administrator workspace first, as in [Configure inference](../../PRIME.md#configure-inference). A fleet's chat needs a model with tool support.

```bash
agentsfleet platform models default use --provider <PROVIDER> --model <MODEL_ID> --workspace <ADMIN_WORKSPACE_ID>
agentsfleet platform models default list
```
```text
<PROVIDER>  <MODEL_ID>  <ADMIN_WORKSPACE_ID>  Default
```

`<ADMIN_WORKSPACE_ID>` is `platform_admin_workspace_id` in the environment's `agentsfleet-admin` item.

### Seed the decision model

A durable task's goal check calls TypeSafe, a decision-only model that the list does not carry. An apply keeps it.
Sync the `decision-typesafe` bag first, and skip this section when `models list` already shows the row.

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

### Replace the decision model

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

## Verify it works

1. Run the diff again. It reads `0 added; 0 changed; 0 deleted`.
2. Run `agentsfleet models list`. It shows the model and its rates.

## Common problems

The command checks the list before it opens the database, and it never retries.

| Symptom | Cause | Action |
|---|---|---|
| Exit code 2 before any step | `ACTION`, `ENV` or the write approval is missing or wrong | Name one environment and get its approval |
| `prices must start with a base price already in force, run with no gap or overlap, and end open and paid` | Some tokens would have no price | Correct the dates, or add the paid price that follows a free offer |
| Another rule after a model's name | The entry breaks that rule | Correct the entry |
| `NOT SEEDED` | The entry has no exact context limit | Read it from the provider's models API, never from marketing text |
| `database error` and a code | The database is down, or a deleted model is still the default | Check the database, or choose another default first |
| `models list` fails, and no run starts on a runner that selects the decision model | The stored decision profile carries a field this build does not read | [Replace the decision model](#replace-the-decision-model) |
| `models delete` refuses the decision model as in use | A runner still selects it | Clear the runner's `decision_model_id` first, as in [Replace the decision model](#replace-the-decision-model) |

A failed write keeps the earlier models and prices. No failure prints a credential.

## Remove or undo

Put the earlier values back in the list, then write it again with a new approval.

## Related pages

- [Models](../../../docs/architecture/models.md#the-model-catalogue)
- [Schema layout](../../../docs/architecture/postgres_schemas.md#model)
