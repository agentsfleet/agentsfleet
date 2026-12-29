// The model catalogue, read from `GET /v1/models`.
//
// This is the CLI's ONLY answer to "which providers and models exist". A
// hand-kept provider list here would be a second list beside the dashboard's,
// and a test that watches a copy drift is not a fix for the copy.
//
// `AddModelEntryDialog.tsx` derives its provider dropdown from
// `uniqueProviders(models)` over this same endpoint; the CLI derives the
// accepted `--provider` set the same way, from the same bytes. A provider
// reaches both surfaces by being seeded into the catalogue
// (rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json → the models playbook), never
// by editing TypeScript.
//
// The catalogue is bearer-authed — it prices the platform's billing spine and
// has no anonymous consumer — which is why every read here takes a token.

import { Effect, Option } from "effect";
import { HttpClient } from "../services/http-client.ts";
import { MODEL_LIBRARY_PATH, QUERY_PROVIDER, QUERY_STARTING_AFTER } from "./api-paths.ts";
import { OPENAI_COMPATIBLE_PROVIDER } from "../constants/custom-endpoint.ts";
import { ServerError, ValidationError, type CliError } from "../errors/index.ts";
import type { Redacted } from "effect/Redacted";

import { decodeCatalogue, type LibraryModel } from "./model-catalogue-schema.ts";
export type { LibraryModel };

// The server says how long a page is. A single unpaged read would silently
// truncate, so the read follows `next_cursor` for the rest. The walk ends when the server reports no next page. A cursor it already
// followed would replay the same pages forever, so a repeat fails the read;
// no page count does.
const paginationError = (): ServerError => new ServerError({
  detail: "The model catalogue did not finish paging",
  suggestion: "retry; if this continues, check the daemon's catalogue cursor",
  code: "MODEL_CATALOGUE_PAGINATION_INVALID", status: 502, requestId: null,
});

interface CatalogueReadOptions {
  /** Restrict the read to one provider's rows (server-side `?provider=`). */
  readonly provider?: string | undefined;
  /** Include advanced rows as well as the default catalogue. */
  readonly advanced?: boolean | undefined;
}

/**
 * Every catalogue row, following `next_cursor` to the end.
 *
 * Errors propagate: a caller that can degrade (the `--provider` check) catches
 * them, and a caller that cannot (the `models` command) reports them.
 */
export const fetchCatalogue = (
  token: Redacted<string> | undefined,
  options: CatalogueReadOptions = {},
): Effect.Effect<ReadonlyArray<LibraryModel>, CliError, HttpClient> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const collected: LibraryModel[] = [];
    const cursors = new Set<string>();
    let cursor: string | undefined;

    for (;;) {
      const params = new URLSearchParams();
      if (options.provider) params.set(QUERY_PROVIDER, options.provider);
      if (cursor) params.set(QUERY_STARTING_AFTER, cursor);
      if (options.advanced) params.set("advanced", "true");

      const body = yield* http.request<unknown>({
        path: params.size === 0 ? MODEL_LIBRARY_PATH : `${MODEL_LIBRARY_PATH}?${params.toString()}`,
        token,
      });

      const res = yield* decodeCatalogue(body);
      collected.push(...res.models);
      const next = res.next_cursor;
      if (typeof next !== "string" || next.length === 0) return collected;
      if (cursors.has(next)) return yield* Effect.fail(paginationError());
      cursors.add(next);
      cursor = next;
    }
  });

/** Provider ids the catalogue actually serves, sorted, deduped. */
export const catalogueProviders = (
  models: ReadonlyArray<LibraryModel>,
): ReadonlyArray<string> => {
  const seen = new Set<string>();
  for (const m of models) {
    const p = m.provider.trim();
    if (p) seen.add(p);
  }
  return [...seen].sort();
};

/**
 * The full accepted `--provider` set: every catalogue provider plus the
 * custom-endpoint sentinel, which is deliberately NOT a catalogue row — it
 * names a user-supplied endpoint, so no seeded model could ever imply it.
 * The dashboard pins it last in its dropdown for the same reason.
 *
 * Module-private: the only consumer is the rejection path below, and the set it
 * builds is observable in that rejection's message. Exporting it would add a
 * public surface whose sole caller lives four lines away.
 */
const acceptedProviders = (
  models: ReadonlyArray<LibraryModel>,
): ReadonlyArray<string> => [...catalogueProviders(models), OPENAI_COMPATIBLE_PROVIDER];

/**
 * Names of coding-agent CLIs that run as a local binary rather than answer
 * over HTTPS. They carry no API key, so they are deliberately absent from the
 * catalogue and always will be — the allowlist does not carry them, and the
 * runner's provider table (rustd/crates/harness/af_providers/src/registry/mod.rs) has no
 * entry to dial them by.
 *
 * This is NOT a provider list and never widens or narrows what is accepted: it
 * only replaces "not in this server's catalogue" with the actual reason for the
 * one mistake a catalogue rejection explains badly. Someone typing `claude-cli`
 * has a specific wrong model in their head, and the accepted-set wall does not
 * correct it.
 */
const CLI_ENGINE_REJECTION =
  "spawns a local CLI and carries no API key, so it cannot back a stored credential yet";

const CLI_ENGINE_NAMES: ReadonlyArray<string> = [
  "claude-cli",
  "claude-code",
  "codex-cli",
  "gemini-cli",
  "openai-codex",
];

const isCliEngine = (provider: string): boolean =>
  CLI_ENGINE_NAMES.includes(provider.toLowerCase());

// Both rejection messages list a set, and both joined it with the same
// separator literal (RULE UFS).
const LIST_SEPARATOR = ", ";

// Absent from the catalogue means UNPRICED, not unreachable. Most of these
// names are dialable — the runner's provider table
// (rustd/crates/harness/af_providers/assets/providers.json, embedded by
// rustd/crates/harness/af_providers/src/registry/mod.rs) names providers the catalogue
// does not price yet — and every one of them is still usable through
// the custom-endpoint sentinel. A bare "not in this server's catalogue" reads
// as "you cannot use this provider", which is false and sends the operator
// looking for a permission they do not need.
const PROVIDER_REJECTED = (provider: string, accepted: ReadonlyArray<string>): string => {
  // The reason replaces the wall rather than joining it — printing both buries
  // the sentence that actually explains the refusal.
  if (isCliEngine(provider)) return `provider '${provider}' ${CLI_ENGINE_REJECTION}`;
  return (
    `provider '${provider}' is not priced in this server's model catalogue. ` +
    `Priced: ${accepted.join(LIST_SEPARATOR)}`
  );
};

const CUSTOM_ENDPOINT_ROUTE =
  `--provider ${OPENAI_COMPATIBLE_PROVIDER} --base-url https://host/v1 --model <m>`;

// The sentinel route is the answer for an unpriced provider and NOT the answer
// for a CLI engine, which spawns a binary and has no HTTP endpoint to point at.
// Offering it there would send the operator to invent a URL that cannot exist.
const PROVIDER_SUGGESTION = (provider: string): string =>
  isCliEngine(provider)
    ? "use a provider that authenticates with an API key; run `agentsfleet models list` to see them"
    : `run \`agentsfleet models list\` to see what this server prices, or reach it directly with ${CUSTOM_ENDPOINT_ROUTE}`;

export interface CatalogueTarget {
  /** The catalogue's spelling of the provider — what gets stored. */
  readonly provider: string;
  /** The model, unchanged. Model ids are case-sensitive at every provider. */
  readonly model: string | undefined;
}

/** Models one provider serves, by catalogue id, sorted. */
const modelsForProvider = (
  models: ReadonlyArray<LibraryModel>,
  provider: string,
): ReadonlyArray<string> => {
  const ids = new Set<string>();
  for (const m of models) {
    if (m.provider === provider && m.id) ids.add(m.id);
  }
  return [...ids].sort();
};

const MODEL_REJECTED = (
  model: string,
  provider: string,
  known: ReadonlyArray<string>,
): string =>
  `model '${model}' is not in this server's catalogue for provider '${provider}'. ` +
  `Available: ${known.join(LIST_SEPARATOR)}`;

const MODEL_SUGGESTION = (provider: string): string =>
  `run \`agentsfleet models list --provider ${provider}\` for the list`;

/**
 * Resolve BOTH identifiers against one catalogue read.
 *
 * `--model` was validated nowhere: a typo stored a credential that reported
 * success and failed at the first event, which is the same defect `--provider`
 * had one flag over. The catalogue already knows every model id per provider,
 * so closing it costs one lookup on a page this call already fetched — not a
 * second round-trip.
 *
 * The model is NOT case-folded. Provider ids are ours to canonicalise; model
 * ids belong to the provider and are case-sensitive there
 * (`accounts/fireworks/models/kimi-k3`, `MiniMaxAI/MiniMax-M3`), so folding
 * one would invent an id the provider does not serve.
 *
 * Three deliberate degradations, all matching what the dashboard does rather
 * than inventing a stricter CLI:
 *
 *   - the read FAILS (offline, expired token, server down) — accept and let
 *     the server arbitrate. The dashboard falls back to a free-text provider
 *     input on the same condition (`AddModelEntryDialog.tsx`,
 *     `providerOptions.length > 0 ? Select : Input`). Refusing would make an
 *     unreachable catalogue mean "you may not store a credential" — a worse
 *     failure than one the server rejects with a typed error.
 *   - the catalogue is EMPTY — a freshly deployed environment before the
 *     models playbook runs. Rejecting everything there would make the
 *     CLI unusable during exactly the provisioning it is used for.
 *   - the provider is the custom-endpoint sentinel — a user-supplied endpoint
 *     serves whatever it serves, and no catalogue row could describe it.
 *
 * Every path still hits full server-side validation, so this buys a fast,
 * local, accurate error message — never a security boundary.
 */
export const resolveCatalogueTarget = (
  provider: string,
  model: string | undefined,
  token: Redacted<string> | undefined,
): Effect.Effect<CatalogueTarget, CliError, HttpClient> =>
  Effect.gen(function* () {
    if (provider === OPENAI_COMPATIBLE_PROVIDER) return { provider, model };

    // Filter server-side first so a valid provider finishes without walking the
    // full catalogue. Only when the filtered read returns empty do we read the
    // full catalogue to distinguish an unknown provider (which needs the full
    // priced list) from an unprovisioned empty catalogue (which fails open).
    const filtered = yield* fetchCatalogue(token, { provider, advanced: true }).pipe(
      Effect.option,
    );
    if (Option.isNone(filtered)) return { provider, model };

    let models = filtered.value;
    if (models.length === 0) {
      const full = yield* fetchCatalogue(token, { advanced: true }).pipe(Effect.option);
      if (Option.isNone(full) || full.value.length === 0) return { provider, model };
      models = full.value;
    }

    const accepted = acceptedProviders(models);
    const match = accepted.find((id) => id.toLowerCase() === provider.toLowerCase());
    if (!match) {
      return yield* Effect.fail(
        new ValidationError({
          detail: PROVIDER_REJECTED(provider, accepted),
          suggestion: PROVIDER_SUGGESTION(provider),
        }),
      );
    }

    const trimmed = model?.trim();
    if (!trimmed) return { provider: match, model };

    // A provider only reaches `accepted` by owning at least one row, so this
    // list is never empty and the check is always meaningful.
    const known = modelsForProvider(models, match);
    if (!known.includes(trimmed)) {
      return yield* Effect.fail(
        new ValidationError({
          detail: MODEL_REJECTED(trimmed, match, known),
          suggestion: MODEL_SUGGESTION(match),
        }),
      );
    }
    return { provider: match, model: trimmed };
  });
