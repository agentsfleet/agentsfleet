import { Database, SQLiteError } from "bun:sqlite";
import { randomBytes } from "node:crypto";
import { writeFileSync } from "node:fs";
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
  const release = () => releaseOwned(lockPath, ownerToken);
  let acquired = false;
  try {
    // Keep `node:fs/promises` for atomic `0o600` creation (`Bun.write` ignores `mode`).
    await fs.writeFile(tmpPath, `${ownerToken}\n`, { mode: LOCK_FILE_MODE });
    for (let attempt = 0; attempt < MAX_LOCK_ATTEMPTS; attempt += 1) {
      try {
        const now = new Date();
        await fs.utimes(tmpPath, now, now);
        await fs.link(tmpPath, lockPath);
        acquired = true;
        return release;
      } catch (err) {
        if (errorCode(err) !== "EEXIST") throw err;
        if (await isLockReclaimable(lockPath, staleMs)) {
          if (await tryReclaimLock(lockPath, staleMs, tmpPath, ownerToken)) {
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
    await removeTemporaryLink(tmpPath, acquired ? release : undefined);
  }
  throw new Error("timed out waiting for credentials refresh lock");
}

async function removeTemporaryLink(tmpPath: string, rollback?: () => Promise<void>): Promise<void> {
  try {
    await unlinkUnlessMissing(tmpPath);
  } catch (err) {
    // No release callback reaches the caller when acquisition throws.
    await rollback?.();
    throw err;
  }
}

function ignoreMissing(err: unknown): undefined {
  if (errorCode(err) !== "ENOENT") throw err;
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
  await fs.unlink(targetPath).catch(ignoreMissing);
}

async function releaseOwned(targetPath: string, ownerToken: string): Promise<void> {
  const current = await Bun.file(targetPath).text().catch(ignoreMissing);
  if (current?.trim() === ownerToken) await unlinkUnlessMissing(targetPath);
}

async function isLockReclaimable(lockPath: string, staleMs: number): Promise<boolean> {
  const stat = await fs.lstat(lockPath).catch(ignoreMissing);
  if (stat === undefined) return false;
  if (stat.isSymbolicLink()) return true;
  const expired = Date.now() - stat.mtimeMs >= staleMs;
  if (!stat.isFile()) return expired;
  const text = await Bun.file(lockPath).text().catch(ignoreMissing);
  if (text === undefined) return false;
  const pidText = text.trim().split(":", 1)[0] ?? "";
  // A slow holder still owns the lock. Age only recovers an ownerless file.
  const pid = Number(pidText);
  if (!POSITIVE_PID_PATTERN.test(pidText) || !Number.isSafeInteger(pid)) return expired;
  // The writer may have released the path and exited during the read.
  return isPidDead(pid) && await Bun.file(lockPath).text().catch(ignoreMissing) === text;
}

async function tryReclaimLock(
  lockPath: string,
  staleMs: number,
  tmpPath: string,
  ownerToken: string,
): Promise<boolean> {
  // This empty, private file keeps a stable inode across marker replacements.
  // SQLite holds the OS lock only during recovery. A crash releases it.
  const mutexPath = `${lockPath}.reclaim.sqlite`;
  try {
    writeFileSync(mutexPath, "", {flag: "wx", mode: LOCK_FILE_MODE});
  } catch (err) {
    if (errorCode(err) !== "EEXIST") throw err;
  }
  const mutex = new Database(mutexPath, {readwrite: true});
  try {
    mutex.run("BEGIN EXCLUSIVE");
    return await reclaimUnderMutex(lockPath, staleMs, tmpPath, ownerToken);
  } catch (err) {
    if (err instanceof SQLiteError && err.code === "SQLITE_BUSY") return false;
    throw err;
  } finally {
    mutex.close();
  }
}

async function reclaimUnderMutex(
  lockPath: string,
  staleMs: number,
  tmpPath: string,
  ownerToken: string,
): Promise<boolean> {
  const reclaimPath = `${lockPath}.reclaim`;
  try {
    // Publish the same fully written owner identity on the shorter guard.
    await fs.link(tmpPath, reclaimPath);
  } catch (err) {
    if (errorCode(err) !== "EEXIST") throw err;
    if (await isLockReclaimable(reclaimPath, staleMs)) {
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
    await releaseOwned(reclaimPath, ownerToken);
  }
  return reclaimed;
}
