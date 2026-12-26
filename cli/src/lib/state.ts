import { randomBytes } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";

import { resolveConfigDir } from "./config-dir.ts";
import { isRecord } from "./guards.ts";

// On-disk state shapes. All files live under the directory `config-dir.ts`
// resolves from the caller-supplied environment, at mode 0o600. JSON is
// parsed permissively — a missing file AND an unparseable one both return the
// fallback; only a read that genuinely fails (EACCES, EIO, EISDIR) raises, and
// lib/state-load.ts is what turns those into a warning. No function here reads the process environment: `runCli` resolves
// its io environment (falling back to the process one) exactly once and
// threads it down, so an injected environment reaches the store instead of
// silently losing to a global.
//
// Session identity (`device_id`, `session_id`, `session_last_active`)
// lives in `telemetry.json` under `src/services/telemetry/`, mirroring
// supabase. State here covers credentials + workspaces only.

export interface StatePaths {
  readonly baseDir: string;
  readonly credentialsPath: string;
  readonly workspacesPath: string;
}

// Every file under baseDir is owner-rw-only: credentials, workspaces.
// Single named const so the policy is enforced from one site.
const STATE_FILE_MODE = 0o600;

// The store's on-disk filenames, named once (RULE UFS) — path resolution and
// the user-facing load warning in cli.ts both reference these.
export const STATE_FILE_CREDENTIALS = "credentials.json";
export const STATE_FILE_CREDENTIALS_LOCK = "credentials.json.lock";
export const STATE_FILE_WORKSPACES = "workspaces.json";

const LOCK_RETRY_DELAY_MS = 25;
const LOCK_MAX_RETRY_DELAY_MS = 250;
// limit: CL04
const LOCK_TIMEOUT_MS = 30_000;
// limit: CL04
const LOCK_STALE_MS = 30_000;
// not a limit: LOCK_TIMEOUT_MS ends the wait first
const MAX_LOCK_ATTEMPTS = 500;

export interface LockOptions {
  readonly retryDelayMs?: number;
  readonly timeoutMs?: number;
  readonly staleMs?: number;
}

export interface Credentials {
  token: string | null;
  refresh_token: string | null;
  expires_at: number | null;
  issuer: string | null;
  client_id: string | null;
  token_endpoint?: string | null;
  revocation_endpoint?: string | null;
  saved_at: number | null;
  api_url: string | null;
}

export interface WorkspaceItem {
  workspace_id: string;
  // Older persisted rows and list responses may carry a missing name.
  // Display callers tolerate this with `name ?? "—"`.
  name: string | null;
  created_at: string | null;
}

export interface Workspaces {
  readonly tenant_id?: string | null;
  current_workspace_id: string | null;
  items: WorkspaceItem[];
}

// The recovery hint both store services put on an UnexpectedError — one
// declaration site (RULE UFS), owned here with the store it describes.
export const STATE_STORE_SUGGESTION =
  "check the CLI config directory permissions and disk space";

// The logged-out record. Returned fresh on each call rather than shared, so a
// caller that mutates what it read cannot corrupt the next reader's fallback.
// One definition for all three sites — the read fallback, what `clear`
// writes, and the entry point's default — so a field added to `Credentials`
// cannot be forgotten at one of them.
export function emptyCredentials(): Credentials {
  return {
    token: null,
    refresh_token: null,
    expires_at: null,
    issuer: null,
    client_id: null,
    token_endpoint: null,
    revocation_endpoint: null,
    saved_at: null,
    api_url: null,
  };
}

// Same contract as `emptyCredentials`: one definition for every site that
// needs the signed-out workspaces record, so a field added to `Workspaces`
// cannot drift at one of them (the entry-point fallback had already lost
// `tenant_id` before this existed).
export function emptyWorkspaces(): Workspaces {
  return {
    tenant_id: null,
    current_workspace_id: null,
    items: [],
  };
}

function isPidDead(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return false;
  } catch (err) {
    return errorCode(err) === "ESRCH";
  }
}

const POSITIVE_PID_PATTERN = /^[1-9]\d*$/;

async function isLockReclaimable(lockPath: string, staleMs: number): Promise<boolean> {
  const stat = await fs.lstat(lockPath).catch(ignoreFsError);
  if (stat === undefined) return false;
  if (stat.isSymbolicLink() || Date.now() - stat.mtimeMs >= staleMs) return true;
  const text = await fs.readFile(lockPath, "utf8").catch(ignoreFsError);
  if (text === undefined) return false;
  const pidText = text.trim().split(":", 1)[0] ?? "";
  return POSITIVE_PID_PATTERN.test(pidText) && isPidDead(Number(pidText));
}

async function tryReclaimLock(lockPath: string, staleMs: number): Promise<boolean> {
  const reclaimPath = `${lockPath}.reclaim`;
  let handle: fs.FileHandle;
  try {
    handle = await fs.open(reclaimPath, "wx", STATE_FILE_MODE);
  } catch (err) {
    if (errorCode(err) !== "EEXIST") throw err;
    const stat = await fs.lstat(reclaimPath).catch(ignoreFsError);
    if (stat !== undefined && Date.now() - stat.mtimeMs >= staleMs) {
      await fs.unlink(reclaimPath).catch(ignoreFsError);
      return true;
    }
    return false;
  }
  let reclaimed = false;
  try {
    if (await isLockReclaimable(lockPath, staleMs)) {
      try {
        await fs.unlink(lockPath);
      } catch (unlinkErr) {
        if (errorCode(unlinkErr) !== "ENOENT") throw unlinkErr;
      }
      reclaimed = true;
    }
  } finally {
    await handle.close();
    await fs.unlink(reclaimPath).catch(ignoreFsError);
  }
  return reclaimed;
}

export async function acquireCredentialsLock(
  env: NodeJS.ProcessEnv,
  options?: LockOptions,
): Promise<() => Promise<void>> {
  const paths = resolveStatePaths(env);
  await ensureBaseDir(paths.baseDir);
  const lockPath = path.join(paths.baseDir, STATE_FILE_CREDENTIALS_LOCK);
  const retryDelayMs = options?.retryDelayMs ?? LOCK_RETRY_DELAY_MS;
  const timeoutMs = options?.timeoutMs ?? LOCK_TIMEOUT_MS;
  const staleMs = options?.staleMs ?? LOCK_STALE_MS;
  const deadline = Date.now() + timeoutMs;
  const ownerToken = `${process.pid}:${randomBytes(8).toString("hex")}`;
  const tmpPath = `${lockPath}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`;
  await fs.writeFile(tmpPath, `${ownerToken}\n`, { mode: STATE_FILE_MODE });

  try {
    for (let attempt = 0; attempt < MAX_LOCK_ATTEMPTS; attempt += 1) {
      try {
        const now = new Date();
        await fs.utimes(tmpPath, now, now);
        await fs.link(tmpPath, lockPath);
        return async () => {
          const current = await fs.readFile(lockPath, "utf8").catch(ignoreFsError);
          if (current?.trim() === ownerToken) {
            await fs.unlink(lockPath).catch(ignoreFsError);
          }
        };
      } catch (err) {
        if (errorCode(err) !== "EEXIST") throw err;
        if (await isLockReclaimable(lockPath, staleMs)) {
          if (await tryReclaimLock(lockPath, staleMs)) {
            continue;
          }
        }
        if (Date.now() >= deadline) break;
        const backoff = Math.min(retryDelayMs * (attempt + 1), LOCK_MAX_RETRY_DELAY_MS);
        const jitter = Math.floor(Math.random() * retryDelayMs);
        await new Promise<void>((resolve) => setTimeout(resolve, backoff + jitter));
      }
    }
  } finally {
    await fs.unlink(tmpPath).catch(ignoreFsError);
  }
  throw new Error("timed out waiting for credentials refresh lock");
}

export async function loadCredentials(env: NodeJS.ProcessEnv): Promise<Credentials> {
  const { credentialsPath } = resolveStatePaths(env);
  return parseCredentialsRecord(await readJsonRecord(credentialsPath));
}

export async function saveCredentials(
  env: NodeJS.ProcessEnv,
  next: Credentials,
): Promise<void> {
  const paths = resolveStatePaths(env);
  await writeJson(paths, paths.credentialsPath, next);
}

export async function clearCredentials(env: NodeJS.ProcessEnv): Promise<void> {
  const paths = resolveStatePaths(env);
  // `saved_at` records when the clear happened, so the record is the empty
  // one with that single field stamped.
  await writeJson(paths, paths.credentialsPath, {
    ...emptyCredentials(),
    saved_at: Date.now(),
  });
}

export async function loadWorkspaces(env: NodeJS.ProcessEnv): Promise<Workspaces> {
  const { workspacesPath } = resolveStatePaths(env);
  return parseWorkspacesRecord(await readJsonRecord(workspacesPath));
}

export async function saveWorkspaces(
  env: NodeJS.ProcessEnv,
  next: Workspaces,
): Promise<void> {
  const paths = resolveStatePaths(env);
  await writeJson(paths, paths.workspacesPath, next);
}

export const stateInternals = {
  resolveStatePaths,
} as const;

function ignoreFsError(): undefined {
  return undefined;
}

function errorCode(err: unknown): unknown {
  return typeof err === "object" && err !== null && "code" in err ? err.code : undefined;
}

function errorName(err: unknown): unknown {
  return typeof err === "object" && err !== null && "name" in err ? err.name : undefined;
}

function resolveStatePaths(env: NodeJS.ProcessEnv): StatePaths {
  const baseDir = resolveConfigDir(env);
  return {
    baseDir,
    credentialsPath: path.join(baseDir, STATE_FILE_CREDENTIALS),
    workspacesPath: path.join(baseDir, STATE_FILE_WORKSPACES),
  };
}

// Owner-only, matching the telemetry writer's mode for the same directory —
// without it the first writer's umask decides whether the credentials
// directory is world-listable.
async function ensureBaseDir(baseDir: string): Promise<void> {
  await fs.mkdir(baseDir, { recursive: true, mode: 0o700 });
}

async function readJsonRecord(filePath: string): Promise<Record<string, unknown> | null> {
  try {
    const raw = await fs.readFile(filePath, "utf8");
    const parsed: unknown = JSON.parse(raw);
    return isRecord(parsed) ? parsed : null;
  } catch (err) {
    if (errorCode(err) === "ENOENT" || errorName(err) === "SyntaxError") return null;
    throw err;
  }
}

function optString(v: unknown): string | null {
  return typeof v === "string" ? v : null;
}

function optFinite(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function parseCredentialsRecord(rec: Record<string, unknown> | null): Credentials {
  if (rec === null) return emptyCredentials();
  return {
    token: optString(rec["token"]),
    refresh_token: optString(rec["refresh_token"]),
    expires_at: optFinite(rec["expires_at"]),
    issuer: optString(rec["issuer"]),
    client_id: optString(rec["client_id"]),
    token_endpoint: optString(rec["token_endpoint"]),
    revocation_endpoint: optString(rec["revocation_endpoint"]),
    saved_at: optFinite(rec["saved_at"]),
    api_url: optString(rec["api_url"]),
  };
}

function parseWorkspacesRecord(rec: Record<string, unknown> | null): Workspaces {
  if (rec === null) return emptyWorkspaces();
  const rawItems = Array.isArray(rec["items"]) ? rec["items"] : [];
  const items: WorkspaceItem[] = [];
  for (const entry of rawItems) {
    if (isRecord(entry) && typeof entry["workspace_id"] === "string") {
      items.push({
        workspace_id: entry["workspace_id"],
        name: optString(entry["name"]),
        created_at: optString(entry["created_at"]),
      });
    }
  }
  return {
    tenant_id: optString(rec["tenant_id"]),
    current_workspace_id: optString(rec["current_workspace_id"]),
    items,
  };
}

// Takes the resolved paths, not the environment: one resolution per
// operation, so a caller's env object mutating between the path computation
// and the directory creation cannot split a write across two directories.
// Writes via a mode-0o600 sibling temp file + chmod + atomic rename so a
// concurrent reader never observes truncated JSON and pre-existing looser
// permissions are always tightened to 0o600.
async function writeJson(
  paths: StatePaths,
  filePath: string,
  value: unknown,
): Promise<void> {
  await ensureBaseDir(paths.baseDir);
  const body = `${JSON.stringify(value, null, 2)}\n`;
  const tmpPath = `${filePath}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`;
  try {
    await fs.writeFile(tmpPath, body, { mode: STATE_FILE_MODE });
    await fs.chmod(tmpPath, STATE_FILE_MODE);
    await fs.rename(tmpPath, filePath);
  } catch (err) {
    await fs.unlink(tmpPath).catch(ignoreFsError);
    throw err;
  }
}
