---
type: explanation
audience: contributor
verified: 2026-12-28
executable: false
---

# Models: which model a fleet uses, and whose key pays for it

> Read this when a fleet uses an unexpected model or you need to trace a token charge.
> See [the index](./README.md), [billing](./billing.md) and the [provider setup guide](https://docs.agentsfleet.net/fleets/model-providers).

## What it is

Each fleet has a model reference, `model_ref`, that determines who pays the provider for tokens.
The daemon stores the owner's model identifier in `fleet.fleets.tenant_model_id`.
For the platform default, the database stores `NULL` and the API returns `platform-default`.

| Posture | `model_ref` names | Key comes from | Tokens billed by |
|---|---|---|---|
| `platform` | `platform-default` | the platform administrator's workspace vault | `agentsfleet`, at catalogue rates |
| `self_managed` | an owner's registered model | the owner's workspace vault | your provider, directly |

Fleets in one account can use different provider keys. In both cases, `agentsfleet` [charges the account for runtime](./billing.md#how-a-line-is-priced).

Each catalogue entry matches one exact `(provider, model_name)` pair. See [Postgres schemas](./postgres_schemas.md#model) for the model tables.

| Question | Answer | Where |
|---|---|---|
| What does a new fleet get? | The body's `model_ref`, else the workspace's selected model | the create in `afd_fleet_lifecycle` |
| Where does the key go? | To the runner's supervisor, outside the sandbox | `ExecutionPolicy.api_key` |

## Why it exists

A team can use the platform model for one fleet and its own provider account for another. The daemon looks up the fleet's model before each run. Changing a provider endpoint takes a catalogue edit without a new deployment.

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

If a run fails before the first model call, check the model registration, catalogue entry and vault key. `Providers::resolve_reference` in `afd_credential` loads these for the owner's model or the platform default. The daemon rejects missing or invalid settings.

`afd_fleet::policy` puts the resolved settings into `ExecutionPolicy`. The model's context window limits each request, and so does its longest prompt where the provider sets one. See [context lifecycle](./context_lifecycle.md) for how the runner shortens the history.

The runner limits output to the smaller of the saved maximum and the space left after encoding the input. If even the pinned input cannot fit, the runner sends no request.

### The platform default

Follow `model.platform_defaults.platform_model_id` to the active `model.platform_models` row. Postgres prevents deletion of that row with `ON DELETE RESTRICT`. The `source_workspace_id` identifies the administrator's workspace that holds the key.

An administrator can change the default with `PUT /v1/admin/platform-keys` without deploying new code.

### The owner's model registry

Each row in `model.tenant_models` pairs one model with a key. Several models can use the same key. The row stores `workspace_id` and `secret_ref`, leaving the provider, endpoint and key material elsewhere.

Look for `selected` to identify the account default. The deferrable constraint `ex_tenant_models_one_selected` allows at most one selected model per tenant when the transaction commits.

See `public/openapi.json` for `/v1/tenants/me/models` and `/v1/tenants/me/provider`. Reads require `secret:read` and leave the registry unchanged. Writes require `secret:write`.

The registry rejects unknown keys and duplicate model and key pairs. To remove a selected entry, change the default first.

`PUT /v1/tenants/me/provider` locks the tenant, adds or updates the entry and moves `selected` in one transaction. `DELETE` on that route restores the platform default.

Set the default for new fleets with `agentsfleet models use`. Supply `--secret <NAME>` with the saved provider secret's name. Check the result with `agentsfleet models current`.

If neither the owner nor the person creating the fleet selects a model, the fleet uses the platform default. Existing fleets keep their [model reference](#changing-a-fleets-model).

`GET /v1/workspaces/{workspace_id}/models` marks the workspace owner's default with `is_default`.
The **New fleet** picker shows that model's name when it is eligible for fleet runs.
Choosing another model on that page applies to the new fleet.

If activation fails, check that the secret contains `api_key` and the catalogue includes the model. The vault rejects deletion of a key while any model entry still references it.

Deleting the key's workspace clears `workspace_id` but preserves the model row. The daemon cannot use that reference until the owner selects a usable model.

### Where the provider key lives

The owner chooses a name for the vault secret. This example uses a fake key.

```json
{
  "provider": "fireworks",
  "api_key": "fw_test_00000000",
  "model": "accounts/fireworks/models/kimi-k3"
}
```

The daemon looks up the exact `(workspace_id, key_name)` pair in `vault.secrets`. A key with the same name in a different workspace cannot replace it.

| The key may be in | The key is never in |
|---|---|
| `vault.secrets`, as envelope ciphertext | an HTTP response a person can read |
| `agentsfleetd` memory, as `af_crypto::secret::SecretString` | daemon, runner or request logs |
| `ExecutionPolicy.api_key`, sent to the runner's supervisor | the sandbox or its `secrets_map` |
| the provider request's authorization header | `loops.active_turns`, `loops.done_turns`, `billing.usage_events` or any other saved row |

`GET /v1/workspaces/{ws}/secrets` reads the public `meta_*` columns without decrypting the secrets. The list type omits `api_key`, so code that tries to set that field cannot compile.

Check `kind` to identify the credential. Writers state `kind` at creation: `custom_endpoint` for `openai-compatible`, `provider_key` for model providers, and `custom_secret` for host sign-ins. Other kinds are `platform_key`, `webhook_secret`, `connection`, and `encryption_key`.

Platform model defaults in the system workspace follow `model-<provider>` and resolve by `(source_workspace_id, meta_provider)`.

### Routing from saved settings

If requests reach the wrong endpoint, check `model.platform_models.inference`. It stores `api`, `base_url`, an optional `dialect`, `max_output_tokens`, an optional `max_input_tokens`, and an optional `inputs` list. The provider and model names identify the row without choosing its endpoint or request format.

The `inputs` list draws from `text`, `image`, `pdf`, `audio`, and `video`. An omitted `inputs` list defaults to `text` and `image`. Every explicit list must include `text` with no duplicate kinds.

Administrators can see entries with missing settings, but fleets cannot use them. `af_providers::settings::Configured` validates the settings and builds a `guffbolt_ai::wire::Route`.

The route selects a request and response format from `rig-core` 0.47.2. The five formats are Chat Completions, Responses, Messages, Gemini `GenerateContent` and Ollama chat.

If the key specifies a `base_url`, the supervisor can send it only to that endpoint. Every endpoint must use HTTPS on a public host, including Ollama. The supervisor checks the destination and follows no redirects.

`guffbolt_ai::log_filter` keeps request bodies, replies and provider error text out of daemon and runner logs.

### The model catalogue

Platform administrators edit the catalogue through `POST`, `PATCH` and `DELETE /v1/admin/models`. Every edit changes `version`.

Signed-in accounts can read the catalogue with `GET /v1/models`. Pass `next_cursor` unchanged as `starting_after` to get the next page. Keep the same filters and page size.

A catalogue entry can be missing from the fleet's model picker. The picker lists only eligible owner entries and the enabled platform default.

The reviewed list is `rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json`. [The models playbook](../../playbooks/operations/models/001_playbook.md) shows the old and new rates, then writes the list in one transaction.

The command refuses a price list with a gap, an overlap or an unpaid end, which would leave requests with no clear price. Each price links to the provider's own site. Each context window links to the provider's models API or OpenRouter's public listing.

An entry states `inference.inputs` when the model reads anything but `text` and `image`. Each stated list pairs with a top-level `inputs_source_url` on the provider's own site, which stays out of Postgres. Every entry links its longest reply to the provider's own site, or to OpenRouter's listing with the reason.

If two entries show the same name, compare their API identifiers. Native Gemini uses `gemini`, while Gemini through OpenRouter uses `openrouter`. They have separate keys, prices and routes.

To check a price in `model.platform_model_prices`, look at `decision_revision_id`. A missing value means the price applies to coding turns. A value identifies the [decision profile](durable_tasks.md#decision-profiles) that uses the price.

A foreign key ensures the profile belongs to the same model. Catalogue imports replace only coding prices, leaving decision prices intact (`afd_admin/src/sql/delete_platform_model_prices.sql`).

### Changing a fleet's model

Use the model picker beside the message field or run `agentsfleet fleet model use <FLEET_ID> <MODEL_REF>`.
The next run uses the new model.
A run already in progress keeps the model and billing rules it received at assignment.

The dashboard and the command both send `PATCH /v1/workspaces/{workspace_id}/fleets/{fleet_id}` with `model_ref`.
The daemon records one `model_changed` turn when the reference changes.
If the model is ineligible, the daemon returns `409 UZ-FLEET-005` and leaves the fleet unchanged.

### Choosing reasoning effort

Use **Reasoning effort** beside the model in New fleet or a fleet conversation. The picker shows choices from the existing workspace model list. The Fireworks and BlazeInfer DeepSeek V4.1 Flash deployments expose Low, High and Max.

A draft or CLI create without a selected effort inherits the model default. Both deployments document High as their default. The shared development platform model is set to Max by the development setup skill.

Use `agentsfleet fleet create "<MESSAGE>" --model <MODEL_REF> --effort max` to set the effort on creation. Use `agentsfleet fleet model use <FLEET_ID> <MODEL_REF> --effort default` to clear a saved override. Copy the model reference from the workspace model list.

The fleet stores the requested level. Switching models clears that preference unless the same update sets another level. The next assignment checks the saved preference against the selected deployment. This applies to interactive, scheduled and webhook turns.

The daemon uses a supported fleet preference first, then a supported shared platform setting. When neither applies, the request omits effort and the provider chooses its default. A subagent assigned a different model uses that model's settings.

The assigned run carries the selected level in `ExecutionPolicy.reasoning_effort`. Conversation requests and tool follow-ups use that level. Context summaries and task evidence omit it. The runner checks the encoder before starting a sandbox. If only the effort is unsupported, the runner clears it and checks admission again locally.

If a requested level is unavailable, the conversation and CLI show a short note with the answer, such as “Medium is unavailable. Used model default (High).” When the provider default is unknown, the note omits the level. The saved preference remains available for future runs. A turn with no unavailable preference shows no note.

The runner returns `effort_fallback` with the requested level and an optional `default_level`. The turn completion, history and detail endpoints carry it separately from the answer text. Remote provider failures and invalid CLI spellings still surface as errors.

The profile must match the provider, model identifier and endpoint. A workspace key on the same reviewed deployment uses the same choices. Custom endpoints without a profile offer no selector. An operator must clear the active platform effort before saving an inference route that cannot use it.

[Provider request encoding](../../rustd/guffbolt-ai/README.md#reasoning-effort) describes the wire fields.

## Limits

- Saving a key checks its format and catalogue entry without calling the provider. An invalid credential can fail on the first turn.
- The runner reports provider failures to the user. It cannot switch to the platform key and charge the account without consent.
- The runner rejects local and private endpoints, including Ollama.
- With your own key, `agentsfleet` counts tokens and charges only for runtime. Check your provider's dashboard for token charges.
- Ollama has no curated tags or published token price. Its configured server supplies tags and prices.

## Related pages

- [Billing](./billing.md): what each posture costs
- [User flow](./user_flow.md): creating a fleet
- [How the runner runs a fleet](./runner_execution.md): the supervisor's provider client
- [Context lifecycle](./context_lifecycle.md): compaction near the model's window
- [`../AUTH.md`](../AUTH.md): scopes and tokens
