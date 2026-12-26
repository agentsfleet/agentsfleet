import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { STATE_DIR_ENV } from "../src/constants/env.ts";
import {
  acquireCredentialsLock,
  STATE_FILE_CREDENTIALS_LOCK,
} from "../src/lib/state-lock.ts";

describe("acquireCredentialsLock edge recovery", () => {
  let dir = "";
  let env: NodeJS.ProcessEnv = {};

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "af-lock-test-"));
    env = { [STATE_DIR_ENV]: dir };
  });

  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
  });

  test("refreshes lock mtime at link time after waiting for a prior holder", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const holderRelease = await acquireCredentialsLock(env, {
      retryDelayMs: 5,
      timeoutMs: 500,
      staleMs: 60_000,
    });
    const waiterPromise = acquireCredentialsLock(env, {
      retryDelayMs: 5,
      timeoutMs: 1_000,
      staleMs: 60_000,
    });
    await new Promise<void>((resolve) => setTimeout(resolve, 60));
    const releasedAt = Date.now();
    await holderRelease();
    const waiterRelease = await waiterPromise;
    expect(statSync(lockPath).mtimeMs).toBeGreaterThanOrEqual(releasedAt - 15);
    await waiterRelease();
  });

  test("paces retries on a fresh .reclaim guard until stale, then recovers", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const reclaimPath = `${lockPath}.reclaim`;
    const past = new Date(Date.now() - 60_000);
    writeFileSync(lockPath, "999999:dead\n");
    utimesSync(lockPath, past, past);
    writeFileSync(reclaimPath, "");
    const started = Date.now();
    const release = await acquireCredentialsLock(env, {
      retryDelayMs: 10,
      timeoutMs: 1_000,
      staleMs: 45,
    });
    expect(Date.now() - started).toBeGreaterThanOrEqual(35);
    await release();
  });

  test("fails fast on an un-unlinkable stale .reclaim directory instead of spinning", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const reclaimPath = `${lockPath}.reclaim`;
    const past = new Date(Date.now() - 60_000);
    writeFileSync(lockPath, "999999:dead\n");
    utimesSync(lockPath, past, past);
    mkdirSync(reclaimPath);
    utimesSync(reclaimPath, past, past);
    let caught: unknown;
    try {
      await acquireCredentialsLock(env, {
        retryDelayMs: 5,
        timeoutMs: 2_000,
        staleMs: 1_000,
      });
    } catch (err) {
      caught = err;
    }
    const code = typeof caught === "object" && caught !== null && "code" in caught ? caught.code : undefined;
    expect(["EISDIR", "EPERM"]).toContain(String(code));
  });
});
