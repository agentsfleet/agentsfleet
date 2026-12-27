// The journeys that need an app the fixture person connected: GitHub and Slack
// for envoy (live-apps) and dispatcher (connected durable tasks).
//
// A connection is one workspace's: a provider account routes to the workspace
// that connected it, and no fixture can make that connection, because it ends
// in the provider's own consent screen. So these journeys probe the person's
// workspaces concurrently via the tenant apps catalogue (checking joined
// workspaces first) and run beside other fleets there.

import type { CreatedFleet } from "./fleet-create.ts";
import type { PrimeFleet } from "./prime-fleets.ts";
import type { PrimeSession, WorkspaceChoice } from "./prime-session.ts";
import path from "node:path";
import { Schema } from "effect";

import { API_URL_ENV, STATE_DIR_ENV } from "../../../src/constants/env.ts";
import { EXIT_CODE } from "../../../src/errors/index.ts";
import { API_URL_DEV } from "./constants.ts";
import { refusalCode } from "./negatives.ts";
import { said } from "./prime-fleets.ts";
import { LIVE_TARGET, removeFleet } from "./prime-session.ts";
import { readCachedWorkspaces } from "./session-cache.ts";

/** Whether this run targets the deployment these journeys run against. */
export const onDeployedDev = LIVE_TARGET === API_URL_DEV;
/** Why a journey here is not run against any other target, for its skip line. */
export const DEPLOYED_DEV_ONLY = `runs only against ${API_URL_DEV}`;

// af_core/src/error_code/fleet.rs: a name this workspace already holds.
const CODE_NAME_TAKEN = "UZ-AGT-006";
const NAME_ATTEMPTS = 50;
const CREATE_TIMEOUT_MS = 120_000;
const PROBE_CONCURRENCY = 6;
const PROBE_TIMEOUT_MS = 30_000;

const AppCatalogueSchema = Schema.Array(Schema.Struct({
  id: Schema.String,
  configured: Schema.Boolean,
  connected: Schema.Boolean,
}));
const CreatedSchema = Schema.Struct({ fleet_id: Schema.String, turn_id: Schema.String });
const CredentialsFileSchema = Schema.Struct({ token: Schema.String });
const WorkspacesFileSchema = Schema.Struct({
  items: Schema.Array(Schema.Struct({ workspace_id: Schema.String })),
});

export interface NamedFleet extends CreatedFleet {
  /** The name the fleet was created under: the fixture's, or the fixture's with a counter. */
  readonly name: string;
}

/**
 * The fixture person's workspace that connected `provider`, probed via
 * `/v1/tenants/me/apps?workspace_id=...` with joined workspaces checked first.
 */
export function connectedWorkspace(provider: string): WorkspaceChoice {
  return async (env) => {
    const apiUrl = env[API_URL_ENV];
    const stateDir = env[STATE_DIR_ENV];
    if (!apiUrl || !stateDir) throw new Error("connectedWorkspace requires API URL and state directory");
    const token = Schema.decodeUnknownSync(CredentialsFileSchema)(
      await Bun.file(path.join(stateDir, "credentials.json")).json(),
    ).token;
    const cached = readCachedWorkspaces(apiUrl, token);
    const workspaceIds = cached
      ? [
          ...cached.items.filter((row) => row.joined === true).map((row) => row.workspace_id),
          ...cached.items.filter((row) => row.joined !== true).map((row) => row.workspace_id),
        ]
      : Schema.decodeUnknownSync(WorkspacesFileSchema)(
          await Bun.file(path.join(stateDir, "workspaces.json")).json(),
        ).items.map((row) => row.workspace_id);

    const states: string[] = [];
    for (let offset = 0; offset < workspaceIds.length; offset += PROBE_CONCURRENCY) {
      const slice = workspaceIds.slice(offset, offset + PROBE_CONCURRENCY);
      const probed = await Promise.all(
        slice.map(async (workspaceId) => {
          const connected = await isProviderConnected(apiUrl, token, workspaceId, provider);
          return { workspaceId, connected };
        }),
      );
      const hit = probed.find((entry) => entry.connected);
      if (hit) return hit.workspaceId;
      for (const entry of probed) states.push(`${entry.workspaceId}: disconnected`);
    }
    throw new Error(`no workspace of the fixture person has connected ${provider} (${states.join("; ")}); ` +
      "a person connects it once from the dashboard's connected apps");
  };
}

/** The values of `names` from the environment. Any that is unset fails, by name and never by value. */
export function requireVariables<Name extends string>(names: ReadonlyArray<Name>): Record<Name, string> {
  const missing = names.filter((name) => !process.env[name]);
  if (missing.length > 0) throw new Error(`unset in the environment: ${missing.join(", ")}`);
  return Object.fromEntries(names.map((name) => [name, process.env[name] ?? ""])) as Record<Name, string>;
}

/**
 * Creates the fixture's fleet in a workspace other suites create fleets in.
 * A name already held there is another suite's fleet, so it is never deleted:
 * the fixture's name is tried with a counter after it instead.
 */
export async function primeFleetBeside(session: PrimeSession, fixture: PrimeFleet, added: string): Promise<NamedFleet> {
  const message = said(fixture.first_message, added);
  for (let attempt = 1; attempt <= NAME_ATTEMPTS; attempt += 1) {
    const name = attempt === 1 ? fixture.name : `${fixture.name}-${attempt}`;
    const result = await session.run(["--json", "fleet", "create", message, "--name", name], CREATE_TIMEOUT_MS);
    if (result.code === 0) {
      const created = Schema.decodeUnknownSync(CreatedSchema)(JSON.parse(result.stdout.trim()));
      session.onClose(() => removeFleet(session, created.fleet_id));
      return { ...created, name };
    }
    if (result.code !== EXIT_CODE.ServerError || refusalCode(result) !== CODE_NAME_TAKEN) {
      throw new Error(`fleet create exited ${result.code}: ${result.stderr.trim()}`);
    }
  }
  throw new Error(`every name from ${fixture.name} to ${fixture.name}-${NAME_ATTEMPTS} is taken in this workspace`);
}

async function isProviderConnected(
  apiUrl: string,
  token: string,
  workspaceId: string,
  provider: string,
): Promise<boolean> {
  const response = await fetch(
    `${apiUrl}/v1/tenants/me/apps?workspace_id=${encodeURIComponent(workspaceId)}`,
    {
      method: "GET",
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      cache: "no-store",
      redirect: "error",
      signal: AbortSignal.timeout(PROBE_TIMEOUT_MS),
    },
  );
  if (!response.ok) {
    await response.body?.cancel();
    throw new Error(`apps catalogue probe for ${provider} in ${workspaceId} answered ${response.status}`);
  }
  const catalogue = Schema.decodeUnknownSync(AppCatalogueSchema)(await response.json());
  return catalogue.some((row) => row.id === provider && row.configured && row.connected);
}
