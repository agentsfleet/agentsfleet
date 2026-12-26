import { chmod, lstat, readFile, rename, unlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { CHECKPOINT_CONFIG_FILE, checkpointLocation, configureCiCheckpoints, hasPrivateCheckpointConfig, writeCheckpointConfig } from "./ci-checkpoints";
import { randomBytes } from "node:crypto";
import { z } from "zod";
import { LocalBootstrapError, configureWebVendors, runOp, saveSecret, type Op, type Request } from "./bootstrap-vault";
import { desiredRows, readModels } from "../../playbooks/operations/models/catalogue.ts";
import { DECISION_MODEL, DECISION_PROVIDER, decisionModel } from "./bootstrap-decision";
import { FIXTURE_KEY } from "../../ui/packages/app/tests/e2e/acceptance/fixtures/constants";

const TIMEOUT_MS = 20_000;
const HTTP_METHOD = {get: "GET", post: "POST"} as const;
const EXCLUSIVE_CREATE = "wx";
const PROVIDER = "anthropic";
const MODEL = "claude-haiku-5-5";
const BLAZE_PROVIDER = "blazeinfer";
const BLAZE_MODEL = "deepseek-ai/deepseek-v4.1-flash-1214";
const PLATFORM_SCOPES = ["runner:register", "runner:read", "model:read", "model:admin", "platform-key:read", "platform-key:admin"];
const PLATFORM_SESSION_ATTEMPTS = 2;
const RUNNERS = "/v1/admin/runners";
const FLEET_RUNNERS = "/v1/admin/runners";
const RUNNER_TIER = "firecracker";
const MODELS = "/v1/admin/models";
const PLATFORM_KEYS = "/v1/admin/platform-keys";
const SYSTEM_WORKSPACE_NAME = "system";
// Each connector app's vault bag, its 1Password item, env prefix, and fields.
const CONNECTOR_APPS: readonly {
  readonly bag: string;
  readonly item: string;
  readonly envPrefix: string;
  readonly fields: readonly string[];
}[] = [
  { bag: "app-github", item: "github-app", envPrefix: "LOCAL_GITHUB_", fields: ["app_id", "app_slug", "client_id", "client_secret", "private_key_pem", "webhook_secret"] },
  { bag: "app-linear", item: "linear-app", envPrefix: "LOCAL_LINEAR_", fields: ["client_id", "client_secret"] },
  { bag: "app-slack", item: "slack-app", envPrefix: "LOCAL_SLACK_", fields: ["client_id", "client_secret", "signing_secret"] },
];
const SIGNING_SECRET = "approval-signing";
const SIGNING_BYTES = 32;
const registrationSchema = z.object({ runner_id: z.uuidv7(), runner_token: z.string().startsWith("agt_r") });
const runnerSelfSchema = z.object({assigned_policy: z.object({decision_model_id: z.string().optional()})});
const runnerPageSchema = z.object({items: z.array(z.object({host_id: z.string()})), next_cursor: z.string().min(1).nullable()});
type PlatformKey = { active: boolean };

/** Refuse a remote target before creating identities or reading provider credentials. */
export function localTarget(value: string, expected: string): string {
  const url = new URL(value);
  if (url.origin !== expected || url.protocol !== "http:" || url.hostname !== "127.0.0.1"
    || url.username || url.password || url.pathname !== "/" || url.search || url.hash) {
    throw new LocalBootstrapError("acceptance bootstrap requires the worktree's loopback API");
  }
  return url.origin;
}

/** Never replace existing encrypted state with a new encryption key. */
export async function privateFile(path: string): Promise<void> {
  const stat = await lstat(path);
  if (!stat.isFile() || stat.isSymbolicLink() || stat.uid !== process.getuid?.() || (stat.mode & 0o077) !== 0)
    throw new LocalBootstrapError("acceptance state must be a private, owned regular file");
}

function api(base: string, token: string): Request {
  return async <T>(method: string, path: string, body?: unknown): Promise<T> => {
    const response = await fetch(`${base}${path}`, {
      method, headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    // Response bodies can contain credentials. Only the status leaves this boundary.
    if (!response.ok) throw new LocalBootstrapError(`local bootstrap ${method} ${path}: HTTP ${response.status}`, response.status);
    return response.json() as Promise<T>;
  };
}

function clerkAdmin() {
  return import("../../ui/packages/app/tests/e2e/acceptance/fixtures/clerk-admin");
}

export async function platformSession() {
  const base = localTarget(process.env.NEXT_PUBLIC_API_URL ?? "", process.env.LOCAL_ACCEPTANCE_API ?? "");
  const namespace = z.string().regex(/^wt_[a-f0-9]{8}$/).parse(process.env.LOCAL_ACCEPTANCE_NAMESPACE);
  const { bootstrapTenant } = await import("../../ui/packages/app/tests/e2e/acceptance/fixtures/bootstrap");
  const { attachJwt, finalizeFixtureMetadata, provisionUser, revokeSession } = await clerkAdmin();
  const fixture = await provisionUser({ key: FIXTURE_KEY.operator,
    email: `local-platform-${namespace}@e2e.agentsfleet.net`, password: crypto.randomUUID() });
  for (let attempt = 1; ; attempt += 1) {
    const delivery = await bootstrapTenant(fixture);
    await finalizeFixtureMetadata(fixture, PLATFORM_SCOPES);
    const { sessionId, sessionJwt } = await attachJwt(fixture);
    const request = api(base, sessionJwt);
    try {
      const { keys } = await request<{ keys: PlatformKey[] }>(HTTP_METHOD.get, PLATFORM_KEYS);
      const workspaceId = await systemWorkspace(request, delivery.workspace_id, process.env.PLATFORM_ADMIN_WORKSPACE_ID);
      return { base, namespace, request, sessionId, primaryWorkspaceId: delivery.workspace_id, workspaceId, keys };
    } catch (error) {
      await revokeSession(sessionId);
      // Clerk's dev webhook can race the local replay and replace the fixture's
      // metadata. Repeat the setup once before saving any provider credentials.
      const refused = error instanceof LocalBootstrapError && (error.status === 401 || error.status === 403);
      if (attempt === PLATFORM_SESSION_ATTEMPTS || !refused) throw error;
    }
  }
}

/** Finds or creates a dedicated fleetless `system` workspace separate from the user's primary workspace. */
export async function systemWorkspace(request: Request, primaryId: string, configuredId?: string): Promise<string> {
  const result = await request<{ items: { id: string; name?: string; role: string }[] }>(HTTP_METHOD.get, "/v1/tenants/me/workspaces");
  const owned = result.items.filter((row) => row.role === "owner");
  if (!owned.some((row) => row.id === primaryId))
    throw new LocalBootstrapError("platform fixture session belongs to a different workspace");
  if (configuredId) {
    const match = owned.find((row) => row.id === configuredId);
    if (!match) throw new LocalBootstrapError("configured system workspace is not owned by the platform fixture");
    return z.uuidv7().parse(match.id);
  }
  const existing = owned.find((row) => row.id !== primaryId && row.name === SYSTEM_WORKSPACE_NAME);
  if (existing) return z.uuidv7().parse(existing.id);
  const created = await request<{ workspace_id: string }>(HTTP_METHOD.post, "/v1/workspaces", { name: SYSTEM_WORKSPACE_NAME });
  return z.uuidv7().parse(created.workspace_id);
}

async function catalogueModel(request: Request, provider: string, model: string): Promise<string | undefined> {
  const schema = z.object({ models: z.array(z.object({ id: z.string(), provider: z.string(), model_id: z.string() })),
    next_cursor: z.string().min(1).nullable() });
  const seen = new Set<string>();
  let cursor: string | null = null;
  do {
    const suffix: string = cursor ? `?starting_after=${encodeURIComponent(cursor)}` : "";
    const page = schema.parse(await request<unknown>(HTTP_METHOD.get, `${MODELS}${suffix}`));
    const found = page.models.find((entry) => entry.provider === provider && entry.model_id === model);
    if (found) return found.id;
    cursor = page.next_cursor;
    if (cursor && seen.has(cursor)) throw new LocalBootstrapError("model catalogue repeated a cursor");
    if (cursor) seen.add(cursor);
  } while (cursor);
  return undefined;
}

async function ensureCatalogueModel(request: Request, provider: string, model: string): Promise<void> {
  if (await catalogueModel(request, provider, model)) return;
  const row = desiredRows(await readModels()).find((entry) => entry.provider === provider && entry.model_name === model);
  if (!row) throw new LocalBootstrapError(`local acceptance model ${provider}/${model} is missing from the checked catalogue`);
  const { provider: rowProvider, model_name, prices, inference, ...metadata } = row;
  await request(HTTP_METHOD.post, MODELS, { provider: rowProvider, model_id: model_name, metadata, prices, inference });
}

export async function configureModel(request: Request, workspaceId: string, keys: PlatformKey[]): Promise<void> {
  if (keys.some((key) => key.active)) return;
  const key = process.env.ANTHROPIC_API_KEY;
  if (!key) throw new LocalBootstrapError("machine configuration must supply ANTHROPIC_API_KEY for initial local setup");
  await ensureCatalogueModel(request, PROVIDER, MODEL);
  await saveSecret(request, workspaceId, `model-${PROVIDER}`, "provider_key", { provider: PROVIDER, api_key: key, model: MODEL });
  await request("PUT", PLATFORM_KEYS, { provider: PROVIDER, source_workspace_id: workspaceId, model: MODEL });
}

/** Seeds the open-weight blazeinfer catalogue row so acceptance file cases can bind it on fresh or reused DBs. */
export async function configureBlazeModel(request: Request): Promise<void> {
  await ensureCatalogueModel(request, BLAZE_PROVIDER, BLAZE_MODEL);
}

/** Runs only on a fresh acceptance database, so later runs never touch 1Password. */
/**
 * A durable task's goal check asks this model whether the task is done. Its key
 * lives in the platform workspace, the only place the daemon reads decision
 * keys from.
 */
export async function configureDecisions(request: Request, workspaceId: string, configuredWorkspace?: string): Promise<string> {
  const key = process.env.TYPESAFE_API_KEY;
  if (!key) throw new LocalBootstrapError("machine configuration must supply TYPESAFE_API_KEY for the task goal check");
  const id = await catalogueModel(request, DECISION_PROVIDER, DECISION_MODEL)
    // The created model's fields are flattened into the reply (AdminModelCreated).
    ?? z.object({ id: z.string() }).parse(await request<unknown>(HTTP_METHOD.post, MODELS, decisionModel())).id;
  if (!configuredWorkspace || configuredWorkspace === workspaceId)
    await saveSecret(request, workspaceId, `decision-${DECISION_PROVIDER}`, "platform_key", { api_key: key });
  return id;
}

/** Runs only on a fresh acceptance database, so later runs never touch 1Password. */
export async function configureConnector(request: Request, workspaceId: string, op: Op = runOp): Promise<void> {
  let vault: string | undefined;
  for (const { bag, item, envPrefix, fields } of CONNECTOR_APPS) {
    const given = givenFields(envPrefix, fields);
    if (given) { await saveSecret(request, workspaceId, bag, "platform_key", given); continue; }
    await saveSecret(request, workspaceId, bag, "platform_key", async () => {
      vault ??= process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT || await connectorVault(op);
      const data: Record<string, string> = {};
      for (const field of fields) data[field] = await op(["read", "--no-newline", `op://${vault}/${item}/${field}`]);
      if (!Object.values(data).every(Boolean)) throw new LocalBootstrapError(`development ${item} fields are required for initial connector setup`);
      return data;
    });
  }
}

/** A caller that resolved every field (a burst machine) passes them in as LOCAL_<APP>_<FIELD>. */
function givenFields(prefix: string, fields: readonly string[]): Record<string, string> | undefined {
  const given: Record<string, string> = Object.fromEntries(fields.map(field => [field, process.env[`${prefix}${field.toUpperCase()}`] ?? ""]));
  return Object.values(given).every(Boolean) ? given : undefined;
}

/** The one development vault holding the GitHub App item. */
async function connectorVault(op: Op): Promise<string> {
  const rows = z.array(z.object({title: z.string(), vault: z.object({id: z.string(), name: z.string().default("")})}))
    .parse(JSON.parse(await op(["item", "list", "--format", "json"])));
  const matches = rows.filter(row => row.title === "github-app" && /(?:^|_)DEV$/.test(row.vault.name));
  const [match] = matches;
  if (matches.length !== 1 || !match) throw new LocalBootstrapError("set ACCEPTANCE_LOCAL_CONNECTOR_VAULT to the development vault holding github-app");
  return match.vault.id;
}

/** Only the dedicated local fixture may gain a signing bag; retries keep its key. */
export async function configureSigning(request: Request, workspaceId: string, configuredWorkspace?: string): Promise<void> {
  if (configuredWorkspace && configuredWorkspace !== workspaceId) return;
  await saveSecret(request, workspaceId, SIGNING_SECRET, "platform_key", {webhook_secret: randomBytes(SIGNING_BYTES).toString("hex")});
}

async function requireFreshHost(request: Request, host: string): Promise<void> {
  const seen = new Set<string>();
  let cursor: string | null = null;
  do {
    const suffix: string = cursor ? `?starting_after=${encodeURIComponent(cursor)}` : "";
    const page = runnerPageSchema.parse(await request<unknown>(HTTP_METHOD.get, `${FLEET_RUNNERS}${suffix}`));
    if (page.items.some(row => row.host_id === host))
      throw new LocalBootstrapError("local runner already registered without its credential record; recover it through operator token rotation before retrying");
    cursor = page.next_cursor;
    if (cursor && seen.has(cursor)) throw new LocalBootstrapError("local runner list repeated a cursor; refusing registration");
    if (cursor) seen.add(cursor);
  } while (cursor);
}

export async function enroll(request: Request, base: string, namespace: string, record: string, decisionModelId: string): Promise<void> {
  if (await Bun.file(record).exists()) {
    await privateFile(record);
    const { runner_token } = registrationSchema.parse(await Bun.file(record).json());
    const self = runnerSelfSchema.parse(await api(base, runner_token)(HTTP_METHOD.get, "/v1/runners/me"));
    // Enrollment is the only place bootstrap sets the policy, so a runner
    // enrolled earlier keeps running without the task goal check.
    if (self.assigned_policy.decision_model_id !== decisionModelId)
      throw new LocalBootstrapError("the reused acceptance runner names no task goal check model; assign it the decision model in the runner configuration or recreate this acceptance database");
    return;
  }
  const pending = `${record}.enrolling`;
  const temporary = `${record}.new`;
  if (await Bun.file(pending).exists() || await Bun.file(temporary).exists())
    throw new LocalBootstrapError("local runner registration is unfinished; inspect its outcome and recover its credential before retrying");
  const host = `local-acceptance-${namespace}`;
  await requireFreshHost(request, host);
  await writeFile(pending, host, {flag: EXCLUSIVE_CREATE, mode: 0o600});
  // The acceptance runner boots Firecracker (`deploy/local/linux-runner.sh`), and
  // the daemon holds a tier to the engine its runner reports.
  const registration = await request(HTTP_METHOD.post, RUNNERS, { host_id: host, labels: [],
    assigned_policy: { durable_tasks_enabled: true, decision_model_id: decisionModelId, sandbox_tier: RUNNER_TIER,
      network_policy: "allow_all", registry_allowlist: [], worker_count: 4 } });
  registrationSchema.parse(registration);
  await writeFile(temporary, `${JSON.stringify(registration)}\n`, { flag: EXCLUSIVE_CREATE, mode: 0o600 });
  await rename(temporary, record);
  await unlink(pending);
}

export async function persistWorkspace(envFile: string, workspaceId: string): Promise<void> {
  await privateFile(envFile);
  const current = await readFile(envFile, "utf8");
  const existing = current.match(/^(?:export )?PLATFORM_ADMIN_WORKSPACE_ID=(.*)$/m);
  if (existing) {
    if (existing[1]?.trim() === workspaceId) return;
    throw new LocalBootstrapError("refusing to replace the configured platform credential workspace");
  }
  const next = current.trimEnd() + `\nPLATFORM_ADMIN_WORKSPACE_ID=${workspaceId}\n`;
  await writeFile(`${envFile}.new`, next, { flag: EXCLUSIVE_CREATE, mode: 0o600 });
  await rename(`${envFile}.new`, envFile);
  await chmod(envFile, 0o600);
}

/**
 * Prepares daemon-level files (the system workspace ID and, when configured,
 * ci-checkpoints.toml) before the restart that precedes seeding platform keys.
 * Returns true when the caller must restart the daemon before seeding secrets.
 */
export async function prepareBootstrapRestart(
  envFile: string,
  workspaceId: string,
  configured: string | undefined,
  checkpoint?: { state: string; vault: string; op?: Op },
): Promise<boolean> {
  const missingConfig = checkpoint !== undefined
    && !(await hasPrivateCheckpointConfig(join(checkpoint.state, CHECKPOINT_CONFIG_FILE)));
  if (configured && !missingConfig) return false;
  if (configured && configured !== workspaceId) {
    throw new LocalBootstrapError("CI checkpoint storage requires the configured platform workspace");
  }
  if (checkpoint && missingConfig) {
    const storage = await checkpointLocation(checkpoint.op ?? runOp, checkpoint.vault);
    await writeCheckpointConfig(checkpoint.state, storage);
  }
  if (!configured) await persistWorkspace(envFile, workspaceId);
  return true;
}

export async function bootstrap(): Promise<void> {
  const record = z.string().min(1).parse(process.env.ACCEPTANCE_LOCAL_RUNNER_RECORD);
  const envFile = z.string().min(1).parse(process.env.LOCAL_DEV_ENV_FILE);
  const { revokeSession } = await clerkAdmin();
  const { base, namespace, request, sessionId, workspaceId, keys } = await platformSession();
  try {
    const configured = process.env.PLATFORM_ADMIN_WORKSPACE_ID;
    const checkpointVault = process.env.ACCEPTANCE_CI_CHECKPOINT_VAULT;
    const checkpoint = checkpointVault
      ? { state: z.string().min(1).parse(process.env.LOCAL_ACCEPTANCE_STATE), vault: checkpointVault }
      : undefined;
    if (await prepareBootstrapRestart(envFile, workspaceId, configured, checkpoint)) {
      console.log("Dedicated system workspace created; restart daemon before seeding platform keys.");
      return;
    }
    if (checkpoint) {
      const storage = await configureCiCheckpoints(request, workspaceId, configured, runOp, checkpoint.vault);
      await writeCheckpointConfig(checkpoint.state, storage);
    }
    await configureWebVendors(request, workspaceId, runOp, configured);
    await configureModel(request, workspaceId, keys);
    await configureBlazeModel(request);
    const decision = await configureDecisions(request, workspaceId, configured);
    await configureSigning(request, workspaceId, configured);
    await configureConnector(request, workspaceId);
    const entries = await request<{ configured: boolean }[]>(
      HTTP_METHOD.get,
      `/v1/tenants/me/connectors?workspace_id=${workspaceId}`,
    );
    if (!entries.some(entry => entry.configured))
      throw new LocalBootstrapError("configured platform credential workspace has no ready connector; repair its provider bags before acceptance");
    await enroll(request, base, namespace, record, decision);
    console.log("Local platform model, decision model, web vendors, connector, and runner configuration ready.");
  } finally {
    await revokeSession(sessionId);
  }
}

if (import.meta.main) {
  try { await bootstrap(); }
  catch (error) {
    // Provider bodies and fixture tokens must never reach shell or CI logs.
    if (error instanceof LocalBootstrapError) console.error(error.message);
    console.error(`Local acceptance bootstrap failed (${error instanceof Error ? error.name : "unknown error"}); credentials withheld.`);
    process.exitCode = 1;
  }
}
