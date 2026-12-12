// Shared Effect-shaped guards every workspace-scoped, auth-required
// command runs at the top of its gen block: require a current
// workspace, resolve a bearer token (env API key over stored login).
//
// `requireWorkspaceId` fails with ConfigError (EXIT_CODE.ConfigError = 5)
// when no workspace is selected. `resolveAuthToken` fails the same way
// when neither stored credentials nor AGENTSFLEET_API_KEY env yield a token.
// Both can also fail with UnexpectedError from the underlying state
// store (disk read failure); commands widen their error channel to
// `ConfigError | UnexpectedError` or just `CliError`.

import { Effect, Option, type Redacted } from "effect";
import { isString } from "../../lib/guards.ts";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { Workspaces } from "../../services/workspaces.ts";
import { validateRequiredApiKeyId, validateRequiredId } from "../../lib/id.ts";
import {
  ConfigError,
  ValidationError,
  type AuthError,
  type UnexpectedError,
} from "../../errors/index.ts";
import { refreshStoredTokenIfNeeded } from "../auth/token-refresh.ts";

export const WORKSPACE_CREATE_USAGE =
  "agentsfleet workspace create <name>" as const;

/**
 * The way out of "no workspace selected", naming only routes that work.
 *
 * Five resolvers worded this four different ways, so they share one sentence
 * now. The base names the two routes EVERY command reaching this guard has:
 * create a workspace, or select one.
 *
 * The override flag is appended by `workspaceMissing` rather than baked in,
 * because not every caller has one: `install` and `approvals list` declare no
 * override and answer `Unrecognized flag` to any. Baking it in sent a person
 * from one refusal straight into another.
 */
const WORKSPACE_MISSING_SUGGESTION =
  `run \`${WORKSPACE_CREATE_USAGE}\` or \`agentsfleet workspace use <id>\`` as const;

/** The workspace override flag, as every command that has one declares it.
 *
 * One spelling now. `list` and `workspace show` carried `--workspace-id` while
 * `connector list`, `memory list` and `schedule list` carried `--workspace`,
 * so no shared refusal sentence could name a flag all of them accept. The
 * survivor matches `--fleet`, which is the only spelling the fleet id flag has
 * ever had — bare noun, no `-id` suffix.
 *
 * A caller still passes it explicitly rather than the guard assuming it,
 * because commands like `install` and `approvals list` declare no override at
 * all and must not suggest one.
 */
export const WORKSPACE_FLAG = "--workspace" as const;

/** "no workspace selected", naming the override flag when the caller has one. */
const workspaceMissing = (overrideFlag?: string): ConfigError =>
  new ConfigError({
    detail: "no workspace selected",
    suggestion:
      overrideFlag === undefined
        ? WORKSPACE_MISSING_SUGGESTION
        : `${WORKSPACE_MISSING_SUGGESTION}, or pass ${overrideFlag} <id>`,
  });
const ASCII_EDGE_WHITESPACE_PATTERN =
  /^[\u0009-\u000d\u0020]+|[\u0009-\u000d\u0020]+$/gu;
const UNICODE_WHITESPACE_ONLY_PATTERN =
  /^[\u00a0\u1680\u2000-\u200a\u202f\u205f\u3000]*$/u;
const WORKSPACE_NAME_UNSAFE_PATTERN =
  /[\u0000-\u001f\u007f-\u009f\u061c\u200e-\u200f\u2028-\u202e\u2066-\u2069]/u;
const WORKSPACE_NAME_UNSAFE_DETAIL =
  "workspace name contains unsupported control or directional formatting characters";

export const requireCreateName = (
  name: string | undefined,
): Effect.Effect<string, ValidationError> => {
  const trimmed = name?.replace(ASCII_EDGE_WHITESPACE_PATTERN, "");
  if (!trimmed || UNICODE_WHITESPACE_ONLY_PATTERN.test(trimmed)) {
    return Effect.fail(
      new ValidationError({
        detail: "workspace create requires <name>",
        suggestion: `usage: ${WORKSPACE_CREATE_USAGE}`,
      }),
    );
  }
  if (WORKSPACE_NAME_UNSAFE_PATTERN.test(trimmed)) {
    return Effect.fail(
      new ValidationError({
        detail: WORKSPACE_NAME_UNSAFE_DETAIL,
        suggestion: `usage: ${WORKSPACE_CREATE_USAGE}`,
      }),
    );
  }
  return Effect.succeed(trimmed);
};

const workspaceIdOr = (
  overrideFlag?: string,
): Effect.Effect<string, ConfigError | UnexpectedError, Workspaces> =>
  Effect.gen(function* () {
    const workspaces = yield* Workspaces;
    const state = yield* workspaces.load;
    if (!state.current_workspace_id) {
      return yield* Effect.fail(workspaceMissing(overrideFlag));
    }
    return state.current_workspace_id;
  });

export const requireWorkspaceId: Effect.Effect<
  string,
  ConfigError | UnexpectedError,
  Workspaces
> = workspaceIdOr();

/**
 * A required value, as an Effect.
 *
 * `requireFlag` in `grant`, `requireValue` in `api_key` and `connector`, and
 * `requireGateId` in `approvals` were four spellings of this three-line
 * function, each with its own argument order.
 */
export const requireValue = (
  value: string | undefined,
  detail: string,
  suggestion: string,
): Effect.Effect<string, ValidationError> =>
  isString(value) && value.length > 0
    ? Effect.succeed(value)
    : Effect.fail(new ValidationError({ detail, suggestion }));

/**
 * A required identifier, validated, as an Effect.
 *
 * `validateRequiredId` returns a `{ ok, message }` record because it predates
 * the Effect layer and is called from both the handler and the flag check.
 * This is the one place that lifts it, so a command never re-derives the
 * refusal: `fleet_schedule` had its own copy, and it was the only command that
 * validated an id at all.
 */
export const requireValidId = (
  value: string | undefined,
  fieldName: string,
  usage: string,
): Effect.Effect<string, ValidationError> => {
  const check = validateRequiredId(value, fieldName);
  if (check.ok) return Effect.succeed(value as string);
  // The two refusals point different ways on purpose. An absent id needs the
  // usage line, because the caller has not typed the flag yet. A malformed one
  // needs the SHAPE: they typed it, so repeating the usage tells them nothing
  // they did not already do.
  const typed = isString(value) && value.trim().length > 0;
  return Effect.fail(
    new ValidationError({
      detail: check.message,
      suggestion: typed ? UUIDV7_SUGGESTION : usage,
    }),
  );
};

export const requireValidApiKeyId = (
  value: string | undefined,
  fieldName: string,
  usage: string,
): Effect.Effect<string, ValidationError> => {
  const check = validateRequiredApiKeyId(value, fieldName);
  if (check.ok) return Effect.succeed(value as string);
  const typed = isString(value) && value.trim().length > 0;
  return Effect.fail(
    new ValidationError({
      detail: check.message,
      suggestion: typed ? API_KEY_ID_SUGGESTION : usage,
    }),
  );
};

/** The usage line a bad `--workspace` points at. */
const WORKSPACE_OVERRIDE_USAGE = "pass --workspace <workspace_id>" as const;
const WORKSPACE_ID_FIELD = "workspace_id" as const;
const UUIDV7_SUGGESTION = "pass a valid uuidv7" as const;
const API_KEY_ID_SUGGESTION = "pass a valid API key ID from `agentsfleet api-keys list`" as const;

/**
 * The workspace a command acts on: the caller's `--workspace` when it named
 * one, otherwise the selected workspace.
 *
 * The override is VALIDATED, never merely trusted. Two commands carried
 * private copies of this resolver and had already drifted apart: `memory`
 * passed an unchecked `--workspace` straight into a URL path, while
 * `schedule` refused a malformed one — so the same typo produced a server
 * 404 from one command and a usage error from the other. A third spelling of
 * the "no workspace selected" suggestion lived in each copy.
 */
export const resolveWorkspaceId = (
  override: string | undefined,
  overrideFlag?: string,
): Effect.Effect<string, ConfigError | UnexpectedError | ValidationError, Workspaces> =>
  isString(override) && override.length > 0
    ? requireValidId(override, WORKSPACE_ID_FIELD, WORKSPACE_OVERRIDE_USAGE)
    : workspaceIdOr(overrideFlag);

export const resolveAuthToken: Effect.Effect<
  Redacted.Redacted<string>,
  AuthError | ConfigError | UnexpectedError,
  CliConfig | Credentials
> = Effect.gen(function* () {
  const config = yield* CliConfig;
  if (Option.isSome(config.accessToken)) return config.accessToken.value;
  const credentials = yield* Credentials;
  const stored = yield* credentials.snapshot;
  if (Option.isNone(stored.accessToken)) {
    return yield* Effect.fail(
      new ConfigError({
        detail: "not authenticated",
        suggestion: "run `agentsfleet login`",
      }),
    );
  }
  return yield* refreshStoredTokenIfNeeded(stored, stored.accessToken.value);
});
