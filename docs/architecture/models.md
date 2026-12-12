---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Models: which model a fleet uses, and whose key pays for it

> Read this when you need to know how a fleet's model is chosen or where its provider key lives. Parent: [`README.md`](./README.md) · Charges: [billing](./billing.md) · User-facing: [docs.agentsfleet.net/fleets/model-providers](https://docs.agentsfleet.net/fleets/model-providers).

## What it is

Each fleet has a model reference, `model_ref`, that determines who pays the provider for tokens.
The daemon stores the owner's model identifier in `fleet.fleets.tenant_model_id`.
For the platform default, the database stores `NULL` and the API returns `platform-default`.

| Posture | `model_ref` names | Key comes from | Tokens billed by |
|---|---|---|---|
| `platform` | `platform-default` | the platform administrator's workspace vault | `agentsfleet`, at catalogue rates |
| `self_managed` | an owner's registered model | the owner's workspace vault | your provider, directly |

Both postures debit the account's wallet for run time ([billing](./billing.md#how-a-line-is-priced)).
Different fleets in one account can use different postures.

The model tables, one row per exact `(provider, model_name)`, are listed in [Postgres schemas](./postgres_schemas.md#model).

| Question | Answer | Where |
|---|---|---|
| What does a new fleet get? | The body's `model_ref`, else the workspace's selected model | the create in `afd_fleet_lifecycle` |
| Where does the key go? | To the runner's supervisor, outside the sandbox | `ExecutionPolicy.api_key` |

## Why it exists

A team either wants `agentsfleet` to pay the model provider, or already has its own provider account and key.
Keeping the choice on the fleet, resolved at each run, lets one account mix both.
Routing comes from saved settings on the catalogue row, so a new endpoint is a settings change and never a deployment.

## How it behaves

### Resolving a run's model

```text
model_ref from fleet.fleets.tenant_model_id
        │
        ├── "platform-default" ──► model.platform_defaults ──► admin workspace vault
        │
        └── owner reference ─────► model.tenant_models ───────► owner workspace vault
                                          │
                       selected model.platform_models row
             model identity · endpoint · API format · context window · max output
                                          │
                                   ExecutionPolicy
                    inference settings, model_context_tokens, api_key
                                          │
                               runner supervisor (outside the sandbox)
```

`Providers::resolve_reference` in `afd_credential` loads the exact registration or platform default, its catalogue row and its vault key.
`afd_fleet::policy` puts the result in `ExecutionPolicy`.
The daemon refuses a run if the configuration is missing or invalid.

The catalogue row's context window bounds each request; [context lifecycle](./context_lifecycle.md) owns compaction.
Each request bounds its output by the saved maximum and the room left after the encoded input.
Pinned input that cannot fit refuses dispatch.

### The platform default

`model.platform_defaults.platform_model_id` points at one `model.platform_models` row, with `ON DELETE RESTRICT`.
`source_workspace_id` names the admin workspace whose vault holds the key.
`PUT /v1/admin/platform-keys` changes the default; it is an admin write, never a deployment.

### The owner's model registry

`model.tenant_models` has one row per configured model and key pair, so many rows can share one vault key.
A row references a key by `workspace_id` and `secret_ref`; it never stores provider, endpoint or key material.
The `selected` flag marks the account's chosen model, held to one per tenant by the deferrable `ex_tenant_models_one_selected` exclusion.

`public/openapi.json` lists the `/v1/tenants/me/models` and `/v1/tenants/me/provider` routes; reads need `secret:read` and writes need `secret:write`.
A read never writes. An add refuses an unknown key or a duplicate pair, and the selected entry cannot be removed.

`PUT /v1/tenants/me/provider` locks the tenant, upserts its entry and moves `selected` in one transaction. `DELETE` on it resets the account to the platform default.

Use `agentsfleet models use` to set the owner's default for new fleets and `agentsfleet models current` to check it.
If neither the owner nor the person creating the fleet selects a model, the fleet uses the platform default.
Existing fleets keep their [model reference](#changing-a-fleets-model).

`GET /v1/workspaces/{workspace_id}/models` marks the workspace owner's default with `is_default`.
The **New fleet** picker shows that model's name when it is eligible for fleet runs.
Choosing another model on that page applies to the new fleet.

Activation refuses a key with no `api_key`, and a model the catalogue lacks.
Deleting a vault key that an entry still references is refused.
Removing the key's workspace clears `workspace_id` and keeps the row; resolution then refuses it until the owner selects a usable model.

### Where the provider key lives

An owner's key is a vault secret under a name the owner chooses, holding JSON like this:

```json
{
  "provider": "fireworks",
  "api_key": "fw_test_00000000",
  "model": "accounts/fireworks/models/kimi-k3"
}
```

`vault.secrets` is keyed by `(workspace_id, key_name)`, and resolution reads that exact pair.
A same-named key in another workspace can never stand in for it.

| The key may be in | The key is never in |
|---|---|
| `vault.secrets`, as envelope ciphertext | an HTTP response a person can read |
| `agentsfleetd` memory, as `af_crypto::secret::SecretString` | daemon, runner or request logs |
| `ExecutionPolicy.api_key`, sent to the runner's supervisor | the sandbox or its `secrets_map` |
| the provider request's authorization header | `exec.inbox`, `exec.messages`, `billing.usage_lines` or any other saved row |

`GET /v1/workspaces/{ws}/secrets` lists keys from non-secret `meta_*` columns and decrypts nothing.
Each row carries a `kind`: `custom_endpoint` for provider `openai-compatible`, `provider_key` for any other provider, and `custom_secret` when there is none.
The list type has no `api_key` field, so leaking one would fail to compile.

### Routing from saved settings

`model.platform_models.inference` holds the non-secret settings: `api`, `base_url`, an optional `dialect` and `max_output_tokens`.
A row with no settings stays visible to administrators and cannot run a fleet.
Provider and model names identify rows; neither chooses a URL or wire format.

`af_providers::settings::Configured` validates the settings and builds a `guffbolt_ai::wire::Route`.
The route picks one of five codecs from `rig-core` 0.47.2: Chat Completions, Responses, Messages, Gemini `GenerateContent` or Ollama chat.
The supervisor sends through a transport that follows no redirects and keeps the outbound address guards.

A key that carries a `base_url` authorizes only that endpoint.
Every saved `base_url` must be HTTPS on a public host, Ollama included.
`guffbolt_ai::log_filter` keeps request bodies, replies and provider error text out of daemon and runner logs.

### The model catalogue

Platform administrators edit the catalogue through `POST`, `PATCH` and `DELETE /v1/admin/models`.
Signed-in accounts read it through `GET /v1/models`, keyset-paged, with a `version` that moves on every change.
The fleet's model picker lists only eligible owner entries and the enabled platform default.

The curated set lives in `rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json`.
A Bun validator checks each identity, source, exact decimal rate, date range and context evidence, and refuses a zero rate without an end date.
The [model catalogue playbook](../../playbooks/operations/model_catalogue/001_playbook.md) reviews a diff, then applies it in one transaction.

Native Gemini is provider `gemini`, and Gemini through OpenRouter is provider `openrouter`.
Their keys, prices and routes stay separate, and display names never replace API identifiers.
A context window comes from the provider's own models API, or OpenRouter's public listing, with its source and time recorded.

Prices share one table, `model.platform_model_prices`. A row with no `decision_revision_id` prices coding turns.

A row naming one prices calls under that [decision profile](durable_tasks.md#decision-profiles), and a foreign key proves the profile belongs to the same model.
Replacing a model's coding prices deletes only coding rows, so decision prices survive a catalogue import (`afd_admin/src/sql/delete_platform_model_prices.sql`).

### Changing a fleet's model

Use the model picker in the fleet's header or run `agentsfleet fleet model use <FLEET_ID> <MODEL_REF>`.
The next run uses the new model.
A run already in progress keeps the model and billing rules it received at assignment.

The dashboard and the command both send `PATCH /v1/workspaces/{workspace_id}/fleets/{fleet_id}` with `model_ref`.
The daemon records one `model_changed` turn when the reference changes.
If the model is ineligible, the daemon returns `409 UZ-FLEET-005` and leaves the fleet unchanged.

## Limits

- **No key test call.** Saving a key checks its shape and catalogue membership but never calls the provider. A bad key fails the first turn.
- **No fallback.** A provider error surfaces to the person; the run never switches from your key to the platform's, which would charge without consent.
- **Public HTTPS endpoints only.** A local or private-network endpoint is refused, Ollama included.
- **No spend metering on your own key.** `agentsfleet` records your tokens but charges run time only; your provider's dashboard shows the token bill.
- **Ollama has no curated tags.** Its tags and prices come from the configured server, and no published token price exists.

## Related pages

- [Billing](./billing.md): what each posture costs
- [User flow](./user_flow.md): creating a fleet
- [How the runner runs a fleet](./runner_execution.md): the supervisor's provider client
- [Context lifecycle](./context_lifecycle.md): compaction near the model's window
- [`../AUTH.md`](../AUTH.md): scopes and tokens
