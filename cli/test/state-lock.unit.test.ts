import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import fs from "node:fs/promises";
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

  // Value: protects=a slow writer keeps exclusive access beyond the stale interval.
  // fails_when=age alone admits a second holder. seam=real file lock in a fresh directory.
  test("an old lock still excludes a second writer while its owner is alive", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const release = await acquireCredentialsLock(env);
    const past = new Date(Date.now() - 60_000);
    utimesSync(lockPath, past, past);
    try {
      await expect(
        acquireCredentialsLock(env, { retryDelayMs: 5, timeoutMs: 30, staleMs: 1_000 }),
      ).rejects.toThrow(/timed out/);
    } finally {
      await release();
    }
    const next = await acquireCredentialsLock(env, { timeoutMs: 200 });
    await next();
  });

  // Value: protects=one reclaimer can remove a dead writer at a time.
  // fails_when=a timeout evicts a live reclaimer. seam=real file system.
  test("respects a live reclaimer even after the stale interval", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const past = new Date(Date.now() - 60_000);
    writeFileSync(lockPath, "999999:dead\n");
    writeFileSync(`${lockPath}.reclaim`, `${process.pid}:active\n`);
    utimesSync(`${lockPath}.reclaim`, past, past);
    await expect(
      acquireCredentialsLock(env, { retryDelayMs: 5, timeoutMs: 30, staleMs: 1_000 }),
    ).rejects.toThrow(/timed out/);
  });

  // Value: protects=only one contender can retire a dead marker.
  // fails_when=a second reclaimer can replace a marker during unlink. seam=paused filesystem unlink.
  test("serializes dead marker eviction before a successor can replace it", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const marker = `${lockPath}.reclaim`;
    writeFileSync(lockPath, "999999:writer\n");
    writeFileSync(marker, "999999:reclaimer\n");
    const entered = Promise.withResolvers<void>();
    const resume = Promise.withResolvers<void>();
    const unlink = fs.unlink;
    let first = true;
    const pause = spyOn(fs, "unlink").mockImplementation(async target => {
      if (first && target === marker) {
        first = false;
        entered.resolve();
        await resume.promise;
      }
      await unlink(target);
    });
    const holder = acquireCredentialsLock(env);
    try {
      await entered.promise;
      const contender = acquireCredentialsLock(env, {timeoutMs: 0}).then(release => release());
      await expect(contender).rejects.toThrow(/timed out/);
      expect(readFileSync(marker, "utf8")).toBe("999999:reclaimer\n");
      expect(readFileSync(lockPath, "utf8")).toBe("999999:writer\n");
    } finally {
      pause.mockRestore();
      resume.resolve();
      const release = await holder;
      await release();
    }
    expect((await fs.readdir(dir)).filter(file => file.endsWith(".tmp") || file.endsWith(".reclaim"))).toEqual([]);
  });

  // Value: protects=the caller can diagnose a guard cleanup failure.
  // fails_when=an unreadable guard is mistaken for a missing file. seam=real directory at the guard path.
  test("surfaces a guard read error during cleanup", async () => {
    const lockPath = join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const marker = `${lockPath}.reclaim`;
    writeFileSync(lockPath, "999999:writer\n");
    const unlink = fs.unlink;
    const replace = spyOn(fs, "unlink").mockImplementation(async target => {
      if (target === lockPath) {
        await unlink(marker);
        mkdirSync(marker);
      }
      await unlink(target);
    });
    try {
      await expect(acquireCredentialsLock(env)).rejects.toMatchObject({code: "EISDIR"});
      expect(statSync(marker).isDirectory()).toBe(true);
    } finally {
      replace.mockRestore();
    }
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
