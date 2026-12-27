import { afterEach, describe, expect, it } from "bun:test";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import {
  CLI_SESSION_CACHE_ENV,
  readCachedSession,
  readCachedWorkspaces,
  revokeAndRemoveSessionCache,
  writeSessionCache,
  type CachedSession,
} from "./session-cache.ts";

const SAMPLE_SESSION: CachedSession = {
  clerkUserId: "user_fixture_1",
  email: "regular@example.test",
  sessionId: "sess_fixture_1",
  sessionJwt: "jwt-fixture-token",
  apiUrl: "https://api-dev.agentsfleet.net",
  workspaces: {
    tenant_id: "01950000-0000-7000-8000-000000000001",
    current_workspace_id: "01950000-0000-7000-8000-000000000002",
    items: [
      {
        workspace_id: "01950000-0000-7000-8000-000000000002",
        name: "Default",
        created_at: "2026-10-19T00:00:00Z",
      },
      {
        workspace_id: "01950000-0000-7000-8000-000000000003",
        name: "Connected Org",
        created_at: "2026-10-19T00:00:00Z",
        joined: true,
      },
    ],
  },
};

describe("CLI acceptance session cache", () => {
  const dirs: string[] = [];
  const originalEnv = process.env[CLI_SESSION_CACHE_ENV];

  afterEach(async () => {
    if (originalEnv === undefined) delete process.env[CLI_SESSION_CACHE_ENV];
    else process.env[CLI_SESSION_CACHE_ENV] = originalEnv;
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) await fs.rm(dir, { recursive: true, force: true });
    }
  });

  it("writes 0600 cache files and resolves sessions by email and workspaces by token", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-cache-test-"));
    dirs.push(dir);
    const cachePath = path.join(dir, "sessions.json");
    await writeSessionCache(cachePath, [SAMPLE_SESSION]);

    const stat = await fs.stat(cachePath);
    expect(stat.mode & 0o777).toBe(0o600);

    process.env[CLI_SESSION_CACHE_ENV] = cachePath;
    expect(readCachedSession(SAMPLE_SESSION.email)).toEqual(SAMPLE_SESSION);
    expect(readCachedSession("unknown@example.test")).toBeNull();
    expect(readCachedWorkspaces(SAMPLE_SESSION.apiUrl, SAMPLE_SESSION.sessionJwt))
      .toEqual(SAMPLE_SESSION.workspaces);
    expect(readCachedWorkspaces(SAMPLE_SESSION.apiUrl, "other-token")).toBeNull();
    expect(readCachedWorkspaces("https://other.example", SAMPLE_SESSION.sessionJwt)).toBeNull();
  });

  it("returns null when unset, missing, or malformed, and removes cache files on cleanup", async () => {
    delete process.env[CLI_SESSION_CACHE_ENV];
    expect(readCachedSession(SAMPLE_SESSION.email)).toBeNull();
    expect(readCachedWorkspaces(SAMPLE_SESSION.apiUrl, SAMPLE_SESSION.sessionJwt)).toBeNull();

    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-cache-test-"));
    dirs.push(dir);
    const missing = path.join(dir, "absent.json");
    process.env[CLI_SESSION_CACHE_ENV] = missing;
    expect(readCachedSession(SAMPLE_SESSION.email)).toBeNull();

    const malformed = path.join(dir, "bad.json");
    await fs.writeFile(malformed, JSON.stringify({ broken: { email: 42 } }));
    process.env[CLI_SESSION_CACHE_ENV] = malformed;
    expect(readCachedSession("broken")).toBeNull();

    await revokeAndRemoveSessionCache(undefined, malformed);
    expect(await fs.stat(malformed).then(() => true).catch(() => false)).toBe(false);

    const truncated = path.join(dir, "truncated.json");
    await fs.writeFile(truncated, '{"broken": ');
    process.env[CLI_SESSION_CACHE_ENV] = truncated;
    expect(readCachedSession("broken")).toBeNull();

    await revokeAndRemoveSessionCache("sk_test_ignored", truncated);
    expect(await fs.stat(truncated).then(() => true).catch(() => false)).toBe(false);
  });

  it("revokes cached sessions over HTTP in bounded batches and always removes the cache file", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-cache-test-"));
    dirs.push(dir);
    const cachePath = path.join(dir, "sessions.json");
    const sessions: CachedSession[] = Array.from({ length: 8 }, (_, index) => ({
      ...SAMPLE_SESSION,
      email: `fixture-${index}@example.test`,
      sessionId: `sess_fixture_${index}`,
    }));
    await writeSessionCache(cachePath, sessions);

    const revoked: string[] = [];
    let activeRequests = 0;
    let maxConcurrent = 0;
    const server = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      async fetch(req) {
        activeRequests += 1;
        maxConcurrent = Math.max(maxConcurrent, activeRequests);
        try {
          expect(req.method).toBe("POST");
          expect(req.headers.get("authorization")).toBe("Bearer sk_test_secret");
          const match = new URL(req.url).pathname.match(/^\/sessions\/([^/]+)\/revoke$/);
          const sessionId = match?.[1] ?? "";
          revoked.push(sessionId);
          if (sessionId === "sess_fixture_3") return new Response("boom", { status: 500 });
          return Response.json({ id: sessionId, status: "revoked" });
        } finally {
          activeRequests -= 1;
        }
      },
    });
    try {
      await revokeAndRemoveSessionCache("sk_test_secret", cachePath, async (secret, sessionId) => {
        const res = await fetch(`${server.url}sessions/${sessionId}/revoke`, {
          method: "POST",
          headers: { Authorization: `Bearer ${secret}` },
          signal: AbortSignal.timeout(5_000),
        });
        if (!res.ok) throw new Error(`revoke failed: ${res.status}`);
      });
    } finally {
      await server.stop(true);
    }

    expect(revoked.sort()).toEqual(sessions.map((session) => session.sessionId).sort());
    expect(maxConcurrent).toBeLessThanOrEqual(6);
    expect(await fs.stat(cachePath).then(() => true).catch(() => false)).toBe(false);
  });
});
