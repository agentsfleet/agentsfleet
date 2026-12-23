// The flag vocabulary the command tree is built from.
//
// One declaration per thing a person can type, because the same flag appears
// on many commands and the wording of its refusal is part of the interface.
// `--fleet <id>` is declared once here and reused by `grant list`, `logs`,
// `memory list` and the rest, rather than each command re-deriving what a
// Fleet id is and what to say when it is not one.
//
// The check is a predicate plus the sentence to print, so the sentence lives
// beside the rule it belongs to rather than inside a thrown error object.

import { Option } from "effect";
import { Flag, Argument } from "effect/cli";
import {
  EXAMPLE_UUIDV7,
  EXPECTED_API_KEY_ID,
  isValidApiKeyId,
  isValidId,
} from "../../lib/id.ts";
import {
  HTTPS_SCHEME_PREFIX,
  OPENAI_COMPATIBLE_PROVIDER,
  SECRET_WRITABLE_KINDS,
} from "../../constants/custom-endpoint.ts";
import { API_KEY_SORTS } from "../../constants/api-key.ts";
import { ACCESS_NAMESPACES } from "../../commands/access/access.ts";
import { REPOSITORY_PROVIDERS } from "../../commands/access/repos.ts";
import { eventTime } from "../../lib/event-time.ts";
import { readFleetAddress } from "../../lib/fleet-address.ts";

const NOT_A_UUIDV7 = `expected uuidv7 format (e.g. ${EXAMPLE_UUIDV7})` as const;
const NOT_AN_API_KEY_ID = EXPECTED_API_KEY_ID;
const NOT_A_FLEET_NAME = "expected @ and a fleet name of 1 to 64 a-z, 0-9 or - characters (e.g. @support-triage)" as const;
const FLEET_NAME_PREFIX = "@" as const;
const FLEET_ID_ARGUMENT = "fleet_id" as const;

// A flag name is the wire form a person types, so each is written once and
// shared by every variant that spells it — `--limit` means the same thing on
// every command that takes it.
const FLAG = {
  cron: "cron",
  data: "data",
  limit: "limit",
  message: "message",
  model: "model",
  name: "name",
  provider: "provider",
  timezone: "timezone",
} as const;

const DESC_CRON = "When to run, as a cron expression (e.g. \"0 9 * * 1-5\" is 9am on weekdays)" as const;
const DESC_MESSAGE = "Message the fleet gets each time the schedule runs" as const;
const WORKSPACE_ID_DESC = "Workspace ID" as const;
const FLEET_ID_DESC = "Fleet ID" as const;
const NEXT_CURSOR = "Continue from the cursor the previous page printed" as const;
const PAGE_SIZE = "How many to show" as const;

// The floor is a shape check: a count of zero or less is not a page size. No
// ceiling sits beside it; the server bounds its own `limit` and its refusal
// names the number, so a copy here would only drift from it.
const LIST_LIMIT_MIN = 1;

// The placeholder a flag advertises in help: `--limit <n>`, `--cursor <token>`.
export const METAVAR = {
  count: "<n>", id: "<id>", token: "<token>", name: "<name>", label: "<label>",
  url: "<url>", host: "<host>", kind: "<kind>", glob: "<glob>", when: "<when>",
  json: "<json>", expression: "<expr>", timezone: "<tz>", status: "<status>",
  message: "<message>", text: "<text>", ref: "<ref>", etag: "<etag>", path: "<path>",
} as const;

/**
 * A positive whole number, checked for shape only.
 *
 * How large a page may be is the server's to say: it bounds its own `limit`,
 * and its refusal reaches the person unchanged.
 */
const INTEGER_PATTERN = /^-?\d+$/;
const NOT_AN_INTEGER = "must be an integer" as const;

export const positiveInt = (name: string) =>
  // Taken as text and converted here, rather than as `Flag.Int`, because the
  // library's own refusal for a non-numeric value reads "Expected a string
  // representing a finite number" — a sentence about parsing. The two
  // refusals a person can earn from one flag should read as one family:
  // `must be an integer`, `must be ≥ 1`.
  Flag.String(name).pipe(
    Flag.filter((value: string) => INTEGER_PATTERN.test(value), () => NOT_AN_INTEGER),
    Flag.map((value: string) => Number.parseInt(value, 10)),
    Flag.filter((n: number) => n >= LIST_LIMIT_MIN, () => `must be ≥ ${LIST_LIMIT_MIN}`),
    Flag.withMetavar(METAVAR.count),
  );

/**
 * An identifier flag, checked before any request goes out.
 *
 * Canonical lowercase uuidv7, matching `af_core::id` on the server — an
 * uppercase alias is the same row in Postgres and a different subject on
 * the bus, so accepting one here would only move the refusal later.
 */
export const requiredIdFlag = (name: string, description: string) =>
  requiredTextFlag(name, description, METAVAR.id).pipe(
    Flag.filter((value: string) => isValidId(value), () => NOT_A_UUIDV7),
  );

// The verbs every resource group spells, named once.
export const VERB = Object.freeze({
  list: "list", show: "show", create: "create", update: "update", delete: "delete",
} as const);

// A parsed optional flag as the command Effects take it.
export const opt = Option.getOrUndefined;

// The command Effects take a page size as the wire's string; the flag already
// refused anything that is not a positive integer, so this only converts back.
export const optNum = (value: Option.Option<number>): string | undefined =>
  Option.match(value, { onNone: () => undefined, onSome: (n) => String(n) });

export const requiredTextFlag = (name: string, description: string, metavar: string = METAVAR.text) =>
  Flag.String(name).pipe(
    Flag.withDescription(description),
    Flag.withMetavar(metavar),
  );

const idFlag = (name: string, description: string) => requiredIdFlag(name, description).pipe(Flag.optional);
export const textFlag = (name: string, description: string, metavar: string = METAVAR.text) =>
  requiredTextFlag(name, description, metavar).pipe(Flag.optional);

export const workspaceFlag = idFlag("workspace", WORKSPACE_ID_DESC);
export const fleetFlag = idFlag("fleet", FLEET_ID_DESC);

export const cursorFlag = textFlag("cursor", NEXT_CURSOR, METAVAR.token);
export const startingAfterFlag = textFlag("starting-after", NEXT_CURSOR, METAVAR.id);

export const listLimitFlag = positiveInt(FLAG.limit).pipe(
  Flag.withDescription(PAGE_SIZE),
  Flag.optional,
);
export const memoryLimitFlag = positiveInt(FLAG.limit).pipe(
  Flag.withDescription("How many entries to show"),
  Flag.optional,
);
export const billingLimitFlag = positiveInt(FLAG.limit).pipe(
  Flag.withDescription("How many charges to show"),
  Flag.optional,
);

// The accepted set is whatever `GET /v1/models` serves on the server the
// caller is pointed at, so it cannot be a literal union here. The handler
// checks it against the live catalogue — the same bytes the dashboard's
// provider dropdown is built from.
export const providerFlag = textFlag(
  FLAG.provider,
  `Provider id from \`agentsfleet models list\` (use '${OPENAI_COMPATIBLE_PROVIDER}' with --base-url for an endpoint the catalogue does not carry)`,
  METAVAR.name,
);

/**
 * The client-side half of the custom-endpoint check.
 *
 * Rejecting a non-https URL at parse time means no request is made at all.
 * The full check — loopback, private ranges, cloud metadata hosts — stays on
 * the server in `base_url_guard`, because only it knows what its own network
 * looks like.
 */
export const baseUrlFlag = Flag.String("base-url").pipe(
  Flag.withDescription(
    "Your provider's https address (needed for a custom endpoint)",
  ),
  Flag.withMetavar(METAVAR.url),
  Flag.filter(
    (raw: string) => {
      const trimmed = raw.trim();
      if (!trimmed.startsWith(HTTPS_SCHEME_PREFIX)) return false;
      try {
        return new URL(trimmed).protocol === "https:";
      } catch {
        return false;
      }
    },
    () => "must be an https URL",
  ),
  Flag.optional,
);

export const apiKeyFlag = textFlag(
  "api-key",
  "Your provider API key (needed unless your custom endpoint takes none)",
  METAVAR.token,
);
export const modelFlag = textFlag(FLAG.model, "Model to use (needed with --provider)", METAVAR.name);
export const dataFlag = textFlag(FLAG.data, "The secret as a JSON object, or @- to read it from stdin", METAVAR.json);
export const dataReplacementFlag = textFlag(
  FLAG.data,
  "The new JSON object, or @- to read it from stdin",
);
export const secretKindFlag = Flag.Literals("kind", SECRET_WRITABLE_KINDS).pipe(
  Flag.withDescription("Secret kind (default: custom_secret, or provider_key/custom_endpoint with --provider)"),
  Flag.withMetavar(METAVAR.kind),
  Flag.optional,
);
export const secretHostFlag = textFlag(
  "host",
  "Host this secret signs in to (e.g. api.stripe.com)",
  METAVAR.host,
);

export const categoryFlag = textFlag("category", "Filter by category", METAVAR.name);
export const actorFlag = textFlag("actor", "Only messages from senders matching this pattern (e.g. webhook:*)", METAVAR.glob);
export const eventTimeFlag = (name: string, relative: boolean) =>
  requiredTextFlag(name, relative ? "A time such as 2026-11-25T09:00:00Z, or a duration such as 2h" : "A time such as 2026-11-25T09:00:00Z", METAVAR.when).pipe(
    Flag.filter((value) => eventTime(value, Date.now(), relative) !== undefined,
      () => relative ? "expected an RFC 3339 timestamp or duration (e.g. 2h)" : "expected an RFC 3339 timestamp"),
    Flag.optional,
  );
export const sinceFlag = eventTimeFlag("since", true);

export const cronFlag = Flag.String(FLAG.cron).pipe(
  Flag.withDescription(DESC_CRON),
  Flag.withMetavar(METAVAR.expression),
);
export const messageFlag = Flag.String(FLAG.message).pipe(
  Flag.withDescription(DESC_MESSAGE),
  Flag.withMetavar(METAVAR.message),
);
export const cronOptionalFlag = textFlag(FLAG.cron, DESC_CRON, METAVAR.expression);
export const messageOptionalFlag = textFlag(FLAG.message, DESC_MESSAGE, METAVAR.message);
export const timezoneFlag = textFlag(FLAG.timezone, "Time zone, e.g. Europe/London", METAVAR.timezone);
export const timezoneDefaultFlag = textFlag(FLAG.timezone, "Time zone, e.g. Europe/London (default: UTC)", METAVAR.timezone);
export const scheduleStatusFlag = textFlag("status", "active or paused", METAVAR.status);

export const sortFlag = Flag.Literals("sort", API_KEY_SORTS).pipe(
  Flag.withDescription("How to sort the list"),
  Flag.withMetavar(`<${API_KEY_SORTS.join("|")}>`),
  Flag.optional,
);

export const keyNameFlag = textFlag(FLAG.name, "A name to recognise the key by");
export const secretNameFlag = textFlag("secret", "Name of a secret saved in this workspace", METAVAR.name);
export const modelOverrideFlag = textFlag(FLAG.model, "Use this model instead of the default", METAVAR.name);
export const fleetAttachFlag = Flag.String("attach").pipe(
  Flag.withDescription("Attach a file (repeatable, up to 20 MiB each)"),
  Flag.withMetavar(METAVAR.path),
  Flag.atLeast(0),
);
export const fleetNameFlag = textFlag(FLAG.name, "Name for the fleet (default: fleet- plus the end of its ID)", METAVAR.name);
export const fleetModelFlag = textFlag(
  FLAG.model,
  "Model reference from the workspace model catalogue (default: the workspace's model)",
  METAVAR.ref,
);

export const forceFlag = Flag.Boolean("force").pipe(
  Flag.withDescription("Replace the saved sign-in without asking"),
  Flag.withDefault(false),
);

// Kept so the flag still parses and the handler can refuse it by name. Logout
// already revokes what it can; a person who reads "all sessions" and believes
// a lost laptop is signed out has been told something untrue, so the flag
// exits with a validation error rather than quietly doing less than it says.
export const logoutAllFlag = Flag.Boolean("all").pipe(
  Flag.withDescription(
    "Not supported: logout already signs out all it can, so this flag is refused",
  ),
  Flag.withDefault(false),
);

// ── Positional arguments ────────────────────────────────────────────

export const idArgument = (name: string, description: string) =>
  Argument.String(name).pipe(
    Argument.withDescription(description),
    Argument.filter((value: string) => isValidId(value), () => NOT_A_UUIDV7),
  );

export const fleetIdArgument = idArgument(FLEET_ID_ARGUMENT, FLEET_ID_DESC);
export const fleetIdOptionalArgument = fleetIdArgument.pipe(Argument.optional);

/**
 * A fleet id, or `@` and the fleet's saved name. `fleet steer` and the
 * fleet's triggers, model and network verbs take it.
 *
 * A value that opens with `@` is held to the address rule the dashboard shares
 * (`lib/fleet-address.ts`), with nothing after the name: the message is its own
 * argument, so a quoted `"@agentbob retry"` is refused here instead of being
 * read as a name and a message. Any other value is checked as an id, exactly as
 * every other fleet command checks one. The name stays `fleet_id` in help and
 * in refusals, so nothing that reads either changes.
 */
export const fleetIdOrNameArgument = Argument.String(FLEET_ID_ARGUMENT).pipe(
  Argument.withDescription("Fleet ID, or @ followed by the fleet's name"),
  Argument.filter(
    (value: string) =>
      value.startsWith(FLEET_NAME_PREFIX) ? readFleetAddress(value)?.rest === "" : isValidId(value),
    (value: string) => (value.startsWith(FLEET_NAME_PREFIX) ? NOT_A_FLEET_NAME : NOT_A_UUIDV7),
  ),
);
export const triggerIdArgument = idArgument("trigger_id", "Trigger ID");
export const modelRefArgument = Argument.String("model_ref").pipe(
  Argument.withDescription("Model ID from `agentsfleet models list`"),
);
export const workspaceIdArgument = idArgument("workspace_id", WORKSPACE_ID_DESC);
export const workspaceIdOptionalArgument = workspaceIdArgument.pipe(Argument.optional);
export const gateIdArgument = idArgument("gate_id", "Request ID from `agentsfleet fleet approvals list`");
export const apiKeyIdArgument = Argument.String("api_key_id").pipe(
  Argument.withDescription("API key ID"),
  Argument.filter((value: string) => isValidApiKeyId(value), () => NOT_AN_API_KEY_ID),
);
// An email or a user ID, and an invite ID or link: plain strings here, because
// each takes two shapes, and the command resolves which before any request.
export const memberArgument = Argument.String("member").pipe(
  Argument.withDescription("The member's email, or their user ID from `agentsfleet members list`"),
);
export const emailArgument = Argument.String("email").pipe(
  Argument.withDescription("The address to invite"),
);
export const inviteArgument = Argument.String("invite").pipe(
  Argument.withDescription("The invite link, or its invite ID"),
);
export const restrictionIdArgument = idArgument("restriction_id", "Restriction ID from `agentsfleet fleet access list`");
export const accessResourceNameArgument = Argument.String("name").pipe(
  Argument.withDescription("Workspace app, secret, or MCP server slug to restrict"),
);
export const accessNamespaceFlag = Flag.Literals("namespace", ACCESS_NAMESPACES).pipe(
  Flag.withDescription("Resource namespace: vault (connected apps and secrets) or mcp (MCP servers)"),
  Flag.withMetavar("<vault|mcp>"),
  Flag.optional,
);
export const repositoryIdArgument = idArgument("repository_id", "Repository ID from `agentsfleet fleet repos list`");
export const repositoryPathArgument = Argument.String("repository").pipe(
  Argument.withDescription("Repository path, such as owner/name"),
);
export const repositoryProviderFlag = Flag.Literals("provider", REPOSITORY_PROVIDERS).pipe(
  Flag.withDescription("Git provider (default: github)"),
  Flag.withMetavar("<github|gitlab>"),
  Flag.optional,
);
export const repositoryBaseFlag = textFlag("base", "Base branch to check out (default: repository default branch)", METAVAR.name);
export const scheduleIdArgument = idArgument("schedule_id", "Schedule ID");
export const turnIdArgument = idArgument("turn_id", "Turn ID");

export const workspaceNameArgument = Argument.String(FLAG.name).pipe(
  Argument.withDescription("Workspace name"),
);
export const secretNameArgument = Argument.String(FLAG.name).pipe(
  Argument.withDescription("Secret name"),
);
export const providerArgument = Argument.String(FLAG.provider).pipe(
  Argument.withDescription("App name, such as github or slack"),
);
export const queryArgument = Argument.String("query").pipe(
  Argument.withDescription("Text to search for"),
);
export const messageArgument = Argument.String(FLAG.message).pipe(
  Argument.withDescription("Message to send"),
  Argument.optional,
);
