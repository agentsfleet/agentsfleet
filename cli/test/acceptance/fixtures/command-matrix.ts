/**
 * Single source of truth for the command-group enumeration the unauth +
 * authenticated acceptance suites iterate over.
 *
 * RULE UFS: every "list of commands" literal lives here once. Specs read
 * from these exports; nothing inlines a command-string list.
 *
 * If a new command surface lands in `cli/src/program/routes.js`,
 * the implementing fleet of THAT change extends the relevant table here
 * and the spec sweeps pick it up automatically.
 */

// A well-formed uuidv7 for rows that need a syntactically valid id to reach
// the rejection under test. Declared before first use — these arrays are
// evaluated at module load, so a bottom-declared const would land in the
// temporal dead zone.
export const EXAMPLE_FLEET_ID = "0192a3b4-c5d6-7e8f-9012-345678901234";

// Root groups. Fleet-scoped resources (grants, approvals, schedule, memory)
// are nested under `fleet` and reached through it.
export const COMMAND_GROUPS: ReadonlyArray<string> = [
  "workspace",
  "api-keys",
  "members",
  "connections",
  "mcp",
  "models",
  "usage",
  "fleet",
];

export interface ReadOnlyCommandRow {
  readonly args: ReadonlyArray<string>;
  readonly label?: string;
  readonly requiredKey?: string;
  readonly isList?: boolean;
  readonly itemsKey?: string;
}

// Per-row fields:
//   args      — argv passed to the CLI (always includes --json).
//   label     — human label for test naming (defaults to `args.join(" ")`).
//   requiredKey — top-level key the JSON envelope MUST carry on success.
//                 Matrix-driven assertion replaces the spec's pinned
//                 `jsonShape` map (which drifted from the CLI's actual
//                 server-passthrough shape per command).
//   isList    — list command. itemsKey names the array field whose
//                length the §4b' / §5b' empty-list sweep inspects.
export const READ_ONLY_COMMANDS: ReadonlyArray<ReadOnlyCommandRow> = [
  { args: ["doctor", "--json"], requiredKey: "checks" },
  { args: ["whoami", "--json"], requiredKey: "email" },
  { args: ["workspace", "list", "--json"], isList: true, itemsKey: "workspaces" },
  { args: ["workspace", "show", "--json"], requiredKey: "workspace_id" },
  { args: ["api-keys", "list", "--json"], isList: true, itemsKey: "items" },
  { args: ["members", "list", "--json"], isList: true, itemsKey: "items" },
  { args: ["connections", "list", "--json"], label: "connections list" },
  { args: ["mcp", "list", "--json"], isList: true, label: "mcp list" },
  // Workspace-scoped, unlike `grant list`: the inbox is every fleet's cards,
  // so it needs no fixture fleet threaded into its argv and belongs here
  // rather than in the per-fleet table below.
  { args: ["fleet", "approvals", "list", "--json"], isList: true, itemsKey: "items" },
  { args: ["models", "current", "--json"], requiredKey: "mode" },
  { args: ["usage", "show", "--json"], requiredKey: "balance_nanos" },
  { args: ["fleet", "list", "--json"], isList: true, itemsKey: "items", label: "fleet list" },
];

export interface PerFleetReadOnlyCommandRow {
  readonly argsHead: ReadonlyArray<string>;
  /** Where the fleet goes in argv: after `--fleet`, or as the command's positional. */
  readonly fleetAs: "flag" | "positional";
  readonly isList?: boolean;
  readonly itemsKey?: string;
  readonly requiredKey?: string;
  readonly group?: string;
}

// Read-only commands scoped to one fleet. The spec threads the fleet it
// primed into each row's argv, as `--fleet <id>` or as the positional the
// command declares. Kept separate from READ_ONLY_COMMANDS (which is
// workspace-scoped): a static argv cannot carry a fleet created at run time.
//
// Every list a fleet's page shows is here: what it can access (grants), what
// it remembers (memory) and what wakes it (schedules and triggers). A fleet
// that has added none answers each with an empty list.
export const PER_AGENTSFLEET_READ_ONLY_COMMANDS: ReadonlyArray<PerFleetReadOnlyCommandRow> = [
  { argsHead: ["fleet", "access", "list"], fleetAs: "flag", isList: true, itemsKey: "items", group: "access" },
  { argsHead: ["fleet", "repos", "list"], fleetAs: "flag", isList: true, itemsKey: "items", group: "repos" },
  { argsHead: ["fleet", "memory", "list"], fleetAs: "flag", isList: true, itemsKey: "items", group: "memory" },
  { argsHead: ["fleet", "schedule", "list"], fleetAs: "positional", isList: true, itemsKey: "schedules" },
  { argsHead: ["fleet", "triggers", "list"], fleetAs: "positional", isList: true, itemsKey: "items" },
];

export interface RequiresIdentifierRow {
  readonly args: ReadonlyArray<string>;
  readonly argName: string;
  readonly apiHits: boolean;
  readonly validatesClient: boolean;
  readonly idKind?: "uuidv7" | "api_key";
  readonly expectedErrorCode?: string;
  readonly clientRejectCode?: string | null;
}

// Per-row flags:
//   apiHits  — `true` iff the CLI dispatches to the live API on a
//              syntactically-valid identifier; `false` for local-only
//              mutators (workspace use/delete). §4c1's "valid-format
//              nonexistent" sweep only iterates rows with `apiHits: true`.
//   validatesClient — `true` iff the handler runs `validateRequiredId`
//              before any dispatch. §4c2's "no-network on invalid-format"
//              invariant only fires for these rows today; other rows are
//              surfaced as Discovery (handlers do not validate IDs
//              client-side and would stress the API).
//   expectedErrorCode — server-side UZ-* code emitted on not-found
//              (only meaningful when `apiHits: true`). The codes are
//              declared in rustd/crates/foundation/af_core/src/error_code/ —
//              fleet.rs, auth.rs and integration.rs carry the three this
//              matrix names.
//   clientRejectCode — CLI-emitted error code when local validation /
//              local lookup rejects the request (apiHits: false rows).
export const REQUIRES_IDENTIFIER: ReadonlyArray<RequiresIdentifierRow> = [
  // `status` takes NO positional — it answers for the workspace. The
  // one-fleet read is `fleet show`, which is the by-ID probe.
  { args: ["fleet", "show"], expectedErrorCode: "UZ-AGT-009", argName: "fleet_id", apiHits: true, validatesClient: true },
  // archive/logs and grant/fleet delete all run validateRequiredId
  // — §4c2 sweep relies on validatesClient: true to fire the no-network
  // invariant against an invalid-format id sample.
  { args: ["fleet", "archive"], expectedErrorCode: "UZ-AGT-009", argName: "fleet_id", apiHits: false, validatesClient: true },
  { args: ["fleet", "logs"], expectedErrorCode: "UZ-AGT-009", argName: "fleet_id", apiHits: false, validatesClient: true },
  { args: ["workspace", "use"], argName: "workspace_id", apiHits: false, validatesClient: true, clientRejectCode: "UNKNOWN_WORKSPACE" },
  { args: ["workspace", "delete"], argName: "workspace_id", apiHits: false, validatesClient: true, clientRejectCode: null },
  // Clerk API key IDs are opaque identifiers (`[A-Za-z0-9_-]{1,128}`), not
  // UUIDv7s; malformed samples with spaces or punctuation are rejected
  // client-side before dialling. A syntactically valid unknown key answers
  // UZ-APIKEY-003 (ERR_APIKEY_NOT_FOUND).
  { args: ["api-keys", "delete"], expectedErrorCode: "UZ-APIKEY-003", argName: "api_key_id", apiHits: true, validatesClient: true, idKind: "api_key" },
  // grant delete also requires --fleet <id>, so the generic single-ID matrix
  // cannot exercise the SERVER probe without a live fleet fixture. The
  // client-side half needs no fixture and was being skipped for no reason:
  // `grant delete not-a-uuid` answers INVALID_ARGUMENT without dialling.
  { args: ["fleet", "access", "allow"], expectedErrorCode: "UZ-ACCESS-002", argName: "restriction_id", apiHits: false, validatesClient: true },
  { args: ["fleet", "repos", "remove"], expectedErrorCode: "UZ-AGT-034", argName: "repository_id", apiHits: false, validatesClient: true },
];

export interface RequiresPositionalArgRow {
  readonly args: ReadonlyArray<string>;
  readonly missingArgName: string;
}

// Commands whose first positional is `<required>` in cli-tree and so
// produce the "missing required argument" rejection (matched by
// `expectMissingArg`'s /missing|required|usage|expected/ regex).
//
// `logs [fleet_id]` has an optional positional. Bare `logs` exits 2 with a
// domain-specific stem that the generic missing-argument check does not match.
export const REQUIRES_POSITIONAL_ARG: ReadonlyArray<RequiresPositionalArgRow> = [
  { args: ["platform", "runners", "show"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "update"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "cordon"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "uncordon"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "undrain"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "drain"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "revoke"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "self-test"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "rotate-token"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "delete"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "history"], missingArgName: "runner_id" },
  { args: ["platform", "runners", "runs"], missingArgName: "runner_id" },
  { args: ["runners", "show"], missingArgName: "runner_id" },
  { args: ["runners", "update"], missingArgName: "runner_id" },
  { args: ["runners", "cordon"], missingArgName: "runner_id" },
  { args: ["runners", "drain"], missingArgName: "runner_id" },
  { args: ["runners", "uncordon"], missingArgName: "runner_id" },
  { args: ["runners", "undrain"], missingArgName: "runner_id" },
  { args: ["runners", "revoke"], missingArgName: "runner_id" },
  { args: ["runners", "self-test"], missingArgName: "runner_id" },
  { args: ["runners", "rotate-token"], missingArgName: "runner_id" },
  { args: ["runners", "delete"], missingArgName: "runner_id" },
  { args: ["platform", "models", "show"], missingArgName: "model_id" },
  { args: ["platform", "models", "update"], missingArgName: "model_id" },
  { args: ["platform", "models", "delete"], missingArgName: "model_id" },
  { args: ["platform", "models", "default", "delete"], missingArgName: "provider" },
  { args: ["platform", "checkpoint-key", "rotate"], missingArgName: "workspace_id" },
  { args: ["workspace", "create"], missingArgName: "name" },
  { args: ["workspace", "use"], missingArgName: "workspace_id" },
  { args: ["workspace", "delete"], missingArgName: "workspace_id" },
  { args: ["api-keys", "revoke"], missingArgName: "api_key_id" },
  { args: ["api-keys", "delete"], missingArgName: "api_key_id" },
  { args: ["members", "show"], missingArgName: "member" },
  { args: ["members", "invite"], missingArgName: "email" },
  { args: ["members", "delete"], missingArgName: "member" },
  { args: ["members", "accept"], missingArgName: "invite" },
  { args: ["fleet", "access", "restrict"], missingArgName: "name" },
  { args: ["fleet", "access", "allow"], missingArgName: "restriction_id" },
  { args: ["fleet", "repos", "add"], missingArgName: "repository" },
  { args: ["fleet", "repos", "remove"], missingArgName: "repository_id" },
  { args: ["fleet", "show"], missingArgName: "fleet_id" },
  { args: ["fleet", "approvals", "show"], missingArgName: "gate_id" },
  { args: ["fleet", "approvals", "approve"], missingArgName: "gate_id" },
  { args: ["fleet", "approvals", "deny"], missingArgName: "gate_id" },
  { args: ["connections", "show"], missingArgName: "provider" },
  { args: ["mcp", "add"], missingArgName: "slug" },
  { args: ["mcp", "enable"], missingArgName: "server" },
  { args: ["mcp", "disable"], missingArgName: "server" },
  { args: ["mcp", "remove"], missingArgName: "server" },
  { args: ["mcp", "probe"], missingArgName: "server" },
  { args: ["fleet", "archive"], missingArgName: "fleet_id" },
  { args: ["fleet", "delete"], missingArgName: "fleet_id" },
  { args: ["fleet", "turns", "show"], missingArgName: "fleet_id" },
  { args: ["fleet", "steer"], missingArgName: "fleet_id" },
  { args: ["fleet", "triggers", "list"], missingArgName: "fleet_id" },
  { args: ["fleet", "triggers", "delete"], missingArgName: "fleet_id" },
  { args: ["fleet", "model", "use"], missingArgName: "fleet_id" },
  { args: ["fleet", "network", "use"], missingArgName: "fleet_id" },
  { args: ["fleet", "memory", "search"], missingArgName: "query" },
  { args: ["secrets", "create"], missingArgName: "name" },
  { args: ["secrets", "update"], missingArgName: "name" },
  { args: ["secrets", "show"], missingArgName: "name" },
  { args: ["secrets", "delete"], missingArgName: "name" },
  { args: ["fleet", "schedule", "create"], missingArgName: "fleet_id" },
  { args: ["fleet", "schedule", "list"], missingArgName: "fleet_id" },
  { args: ["fleet", "schedule", "update"], missingArgName: "fleet_id" },
  { args: ["fleet", "schedule", "delete"], missingArgName: "fleet_id" },
  { args: ["fleet", "schedule", "show"], missingArgName: "fleet_id" },
];

// Every command node that owns subcommands AND does nothing itself. Invoked
// bare each must print its help on STDOUT and exit 0 — the body has to survive
// a pipe, which it did not before M171 (the previous parser routed a group's bare
// invocation through `help({ error: true })`, i.e. stderr).
//
// A node that owns subcommands and ALSO runs is listed in
// ACTION_GROUP_NODES instead, since asserting it prints help would assert the
// opposite of what it is for.
export const GROUP_NODES: ReadonlyArray<ReadonlyArray<string>> = [
  ["platform"],
  ["platform", "runners"],
  ["platform", "models"],
  ["platform", "models", "default"],
  ["platform", "checkpoint-key"],
  ["runners"],
  ["workspace"],
  ["api-keys"],
  ["members"],
  ["connections"],
  ["mcp"],
  ["fleet", "access"],
  ["fleet", "repos"],
  ["fleet", "approvals"],
  ["models"],
  ["usage"],
  ["fleet"],
  ["secrets"],
  ["fleet", "schedule"],
  ["fleet", "memory"],
  ["fleet", "triggers"],
  ["fleet", "model"],
  ["fleet", "network"],
];

// Nodes that own subcommands and carry their own action. Bare invocation runs
// the command, so these are excluded from the print-help-and-exit-0 sweep and
// covered by their own command's tests instead.
export const ACTION_GROUP_NODES: ReadonlyArray<ReadonlyArray<string>> = [
  ["fleet", "turns"],
];

// A value-taking flag with its value omitted. The parser raises
// optionMissingArgument at parse time, so no state or network is involved.
export const MISSING_OPTION_VALUE: ReadonlyArray<ReadonlyArray<string>> = [
  ["fleet", "logs", "--fleet"],
  ["fleet", "list", "--limit"],
  ["usage", "show", "--limit"],
  ["fleet", "memory", "list", "--fleet"],
  ["fleet", "access", "list", "--fleet"],
  ["fleet", "repos", "list", "--fleet"],
  ["connections", "list", "--workspace"],
  ["mcp", "list", "--workspace"],
  ["mcp", "add", "docs", "--url"],
  ["mcp", "add", "docs", "--auth-kind"],
];

// A required option omitted entirely.
export const MISSING_REQUIRED_OPTION: ReadonlyArray<ReadonlyArray<string>> = [
  ["fleet", "schedule", "create", EXAMPLE_FLEET_ID],
  ["mcp", "add", "docs"],
];

// Commands whose required input is a FLAG the handler validates, not a
// parser declaration. They already spoke the house error shape before
// M171; they are swept alongside the parser rows so both dialects are
// proven to have converged on one shape and one exit code.
export const HANDLER_VALIDATED_REQUIRED_FLAG: ReadonlyArray<ReadonlyArray<string>> = [
  ["fleet", "logs"],
  ["fleet", "access", "list"],
  ["fleet", "repos", "list"],
  ["fleet", "memory", "list"],
  ["fleet", "create"],
];

// A syntactically valid invocation whose identifier is malformed. The guard
// runs client-side, so the rejection carries the same shape with no request.
export const MALFORMED_ID_INVOCATIONS: ReadonlyArray<ReadonlyArray<string>> = [
  ["fleet", "logs", "--fleet", "not-a-uuid"],
  ["fleet", "archive", "not-a-uuid"],
  ["fleet", "delete", "not-a-uuid"],
  ["fleet", "triggers", "delete", EXAMPLE_FLEET_ID, "not-a-uuid"],
];


export const INVALID_ID_SAMPLES: ReadonlyArray<string> = [
  "not-a-uuid",
  "foo",
  "abc def",
];

export const INVALID_API_KEY_ID_SAMPLES: ReadonlyArray<string> = [
  "bad id!",
  "foo/bar",
  "abc def",
];

export const AUTH_REQUIRED_REPRESENTATIVE: ReadonlyArray<ReadonlyArray<string>> = [
  ["doctor"],
  ["workspace", "list"],
  ["api-keys", "list"],
  ["members", "list"],
  ["connections", "list"],
  ["mcp", "list"],
  ["usage", "show"],
  ["fleet", "list"],
  // The catalogue is bearer-authed
  // (rustd/crates/daemon/afd_api_tenant/src/handler/tenant/models/mod.rs), so `models`
  // must fail on the auth guard rather than dialing and surfacing a transport
  // error — the read happens before there is anything to read with.
  ["models", "list"],
];
