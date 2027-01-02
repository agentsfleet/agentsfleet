import { spyOn, test } from "bun:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import {
  acquireCredentialsLock,
  STATE_FILE_CREDENTIALS_LOCK,
  stateInternals,
} from "../src/lib/state.ts";
import { STATE_DIR_ENV } from "../src/constants/env.ts";

// No process-environment save/restore dance here, deliberately: the suite
// preload (test/setup.ts) sets the process variable, so these passing proves
// resolution honours ONLY the supplied environment.

test("resolveStatePaths defaults to the XDG-style config directory from an empty supplied environment", () => {
  const paths = stateInternals.resolveStatePaths({});
  const expectedBase = path.join(os.homedir(), ".config", "agentsfleet");
  assert.equal(paths.baseDir, expectedBase);
  assert.equal(paths.credentialsPath, path.join(expectedBase, "credentials.json"));
  assert.equal(paths.workspacesPath, path.join(expectedBase, "workspaces.json"));
});

test("resolveStatePaths honors the supplied environment's state-dir override", () => {
  const paths = stateInternals.resolveStatePaths({ [STATE_DIR_ENV]: "/tmp/agentsfleet-state-test" });
  assert.equal(paths.baseDir, "/tmp/agentsfleet-state-test");
  assert.equal(paths.credentialsPath, "/tmp/agentsfleet-state-test/credentials.json");
  assert.equal(paths.workspacesPath, "/tmp/agentsfleet-state-test/workspaces.json");
});

test("acquireCredentialsLock immediately reclaims a lock owned by a dead PID", async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "af-lock-dead-"));
  try {
    const lockPath = path.join(dir, STATE_FILE_CREDENTIALS_LOCK);
    await fs.writeFile(lockPath, "999999:deadtoken\n", "utf8");
    const release = await acquireCredentialsLock(
      { [STATE_DIR_ENV]: dir },
      { timeoutMs: 200, staleMs: 60_000, retryDelayMs: 5 },
    );
    const written = (await fs.readFile(lockPath, "utf8")).trim();
    assert.equal(written.startsWith(`${process.pid}:`), true);
    await release();
    await assert.rejects(() => fs.lstat(lockPath), /ENOENT/);
  } finally {
    await fs.rm(dir, { recursive: true, force: true });
  }
});

test("acquireCredentialsLock waits while a live PID or malformed PID holds the lock and times out if unreleased", async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "af-lock-live-"));
  try {
    const lockPath = path.join(dir, STATE_FILE_CREDENTIALS_LOCK);
    await fs.writeFile(lockPath, `${process.pid}:live\n`, "utf8");
    await assert.rejects(
      () =>
        acquireCredentialsLock(
          { [STATE_DIR_ENV]: dir },
          { timeoutMs: 30, staleMs: 60_000, retryDelayMs: 5 },
        ),
      /timed out waiting for credentials refresh lock/,
    );
    await fs.writeFile(lockPath, "999999junk\n", "utf8");
    await assert.rejects(
      () =>
        acquireCredentialsLock(
          { [STATE_DIR_ENV]: dir },
          { timeoutMs: 30, staleMs: 60_000, retryDelayMs: 5 },
        ),
      /timed out waiting for credentials refresh lock/,
    );
  } finally {
    await fs.rm(dir, { recursive: true, force: true });
  }
});

test("acquireCredentialsLock reclaims symlink locks, cleans up stale reclaim locks, and never unlinks a successor's lock", async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "af-lock-edges-"));
  try {
    const lockPath = path.join(dir, STATE_FILE_CREDENTIALS_LOCK);
    const reclaimPath = `${lockPath}.reclaim`;
    await fs.symlink("/nonexistent-target", lockPath);
    await fs.writeFile(reclaimPath, "", "utf8");
    const past = new Date(Date.now() - 120_000);
    await fs.utimes(reclaimPath, past, past);

    const releaseFirst = await acquireCredentialsLock(
      { [STATE_DIR_ENV]: dir },
      { timeoutMs: 200, staleMs: 60_000, retryDelayMs: 5 },
    );
    // Simulate a successor taking over after expiry: releaseFirst must not delete successor's lock.
    await fs.writeFile(lockPath, `${process.pid}:successor\n`, "utf8");
    await releaseFirst();
    const surviving = (await fs.readFile(lockPath, "utf8")).trim();
    assert.equal(surviving, `${process.pid}:successor`);
  } finally {
    await fs.rm(dir, { recursive: true, force: true });
  }
});

test("acquireCredentialsLock propagates unexpected link or reclaim errors", async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "af-lock-err-"));
  const linkSpy = spyOn(fs, "link").mockRejectedValueOnce(Object.assign(new Error("EACCES"), { code: "EACCES" }));
  try {
    await assert.rejects(
      () => acquireCredentialsLock({ [STATE_DIR_ENV]: dir }, { timeoutMs: 50 }),
      /EACCES/,
    );
  } finally {
    linkSpy.mockRestore();
  }
  const lockPath = path.join(dir, STATE_FILE_CREDENTIALS_LOCK);
  // The caller cannot release a newly linked lock if temp cleanup rejects.
  const cleanupSpy = spyOn(fs, "unlink").mockRejectedValueOnce(Object.assign(new Error("EIO"), {code: "EIO"}));
  try {
    await assert.rejects(acquireCredentialsLock({ [STATE_DIR_ENV]: dir }), {code: "EIO"});
    await assert.rejects(fs.lstat(lockPath), {code: "ENOENT"});
  } finally {
    cleanupSpy.mockRestore();
  }
  await fs.writeFile(lockPath, "999999:dead\n", "utf8");
  const reclaimSpy = spyOn(fs, "link")
    .mockRejectedValueOnce(Object.assign(new Error("EEXIST"), { code: "EEXIST" }))
    .mockRejectedValueOnce(Object.assign(new Error("EIO"), { code: "EIO" }));
  try {
    await assert.rejects(
      () => acquireCredentialsLock({ [STATE_DIR_ENV]: dir }, { timeoutMs: 50 }),
      /EIO/,
    );
  } finally {
    reclaimSpy.mockRestore();
    await fs.rm(dir, { recursive: true, force: true });
  }
});
