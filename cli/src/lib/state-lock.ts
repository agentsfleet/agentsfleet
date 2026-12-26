import { randomBytes } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";

import { resolveConfigDir } from "./config-dir.ts";

const LOCK_FILE_MODE = 0o600;
const LOCK_RETRY_DELAY_MS = 25;
const LOCK_MAX_RETRY_DELAY_MS = 250;
// limit: CL04
const LOCK_TIMEOUT_MS = 30_000;
// limit: CL04
const LOCK_STALE_MS = 30_000;
// not a limit: LOCK_TIMEOUT_MS ends the wait first
const MAX_LOCK_ATTEMPTS = 500;
const POSITIVE_PID_PATTERN = /^[1-9]\d*$/;

export const STATE_FILE_CREDENTIALS_LOCK = "credentials.json.lock";

export interface LockOptions {
  readonly retryDelayMs?: number;
  readonly timeoutMs?: number;
  readonly staleMs?: number;
}

export async function acquireCredentialsLock(
  env: NodeJS.ProcessEnv,
  options?: LockOptions,
): Promise<() => Promise<void>> {
  const baseDir = resolveConfigDir(env);
  await fs.mkdir(baseDir, { recursive: true, mode: 0o700 });
  const lockPath = path.join(baseDir, STATE_FILE_CREDENTIALS_LOCK);
  const retryDelayMs = options?.retryDelayMs ?? LOCK_RETRY_DELAY_MS;
  const timeoutMs = options?.timeoutMs ?? LOCK_TIMEOUT_MS;
  const staleMs = options?.staleMs ?? LOCK_STALE_MS;
  const deadline = Date.now() + timeoutMs;
  const ownerToken = `${process.pid}:${randomBytes(8).toString("hex")}`;
  const tmpPath = `${lockPath}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`;

  try {
    // Keep `node:fs/promises` for atomic `0o600` creation (`Bun.write` ignores `mode`).
    await fs.writeFile(tmpPath, `${ownerToken}\n`, { mode: LOCK_FILE_MODE });
    for (let attempt = 0; attempt < MAX_LOCK_ATTEMPTS; attempt += 1) {
      try {
        const now = new Date();
        await fs.utimes(tmpPath, now, now);
        await fs.link(tmpPath, lockPath);
        return async () => {
          const current = await Bun.file(lockPath).text().catch(ignoreFsError);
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

function ignoreFsError(): undefined {
  return undefined;
}

function errorCode(err: unknown): unknown {
  return typeof err === "object" && err !== null && "code" in err ? err.code : undefined;
}

function isPidDead(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return false;
  } catch (err) {
    return errorCode(err) === "ESRCH";
  }
}

async function unlinkUnlessMissing(targetPath: string): Promise<void> {
  try {
    await fs.unlink(targetPath);
  } catch (err) {
    if (errorCode(err) !== "ENOENT") throw err;
  }
}

async function isLockReclaimable(lockPath: string, staleMs: number): Promise<boolean> {
  const stat = await fs.lstat(lockPath).catch(ignoreFsError);
  if (stat === undefined) return false;
  if (stat.isSymbolicLink() || Date.now() - stat.mtimeMs >= staleMs) return true;
  const text = await Bun.file(lockPath).text().catch(ignoreFsError);
  if (text === undefined) return false;
  const pidText = text.trim().split(":", 1)[0] ?? "";
  return POSITIVE_PID_PATTERN.test(pidText) && isPidDead(Number(pidText));
}

async function tryReclaimLock(lockPath: string, staleMs: number): Promise<boolean> {
  const reclaimPath = `${lockPath}.reclaim`;
  let handle: fs.FileHandle;
  try {
    handle = await fs.open(reclaimPath, "wx", LOCK_FILE_MODE);
  } catch (err) {
    if (errorCode(err) !== "EEXIST") throw err;
    const stat = await fs.lstat(reclaimPath).catch(ignoreFsError);
    if (stat !== undefined && Date.now() - stat.mtimeMs >= staleMs) {
      await unlinkUnlessMissing(reclaimPath);
      return true;
    }
    return false;
  }
  let reclaimed = false;
  try {
    if (await isLockReclaimable(lockPath, staleMs)) {
      await unlinkUnlessMissing(lockPath);
      reclaimed = true;
    }
  } finally {
    await handle.close().catch(ignoreFsError);
    await fs.unlink(reclaimPath).catch(ignoreFsError);
  }
  return reclaimed;
}
