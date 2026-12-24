// The acceptance and daemon environment files, the local target and the platform fixture refresh.

import { beforeEach, describe, expect, spyOn, test } from "bun:test";
import { chmodSync, existsSync, readFileSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { localTarget, platformSession } from "./bootstrap";
import { fakeFetch, installHooks, LOCAL_API, root, ROOT, SCRIPT, SHELL_TIMEOUT_MS } from "./bootstrap.fixture";

installHooks();

describe("acceptance environment file", () => {
  let file = "";
  let env: Record<string, string | undefined> = {};

  beforeEach(() => {
    file = join(root, "acceptance.env");
    env = { ...process.env, DEV_STATE: root, DEV_ID: "wt_1234abcd", LOCAL_DEV_ENV_FILE: file, DEV_DB: "dev_wt_1234abcd" };
    delete env.AGENTSFLEET_LOCAL_ACCEPTANCE_ENV_FILE;
    delete env.ENCRYPTION_MASTER_KEY;
  });

  function runBootstrap(): { exitCode: number; stdout: string; stderr: string } {
    const result = Bun.spawnSync(["bash", "-c", SCRIPT, "--", ROOT], {
      env, stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: SHELL_TIMEOUT_MS,
    });
    return { exitCode: result.exitCode, stdout: result.stdout.toString(), stderr: result.stderr.toString() };
  }

  test("creates private configuration and reuses encryption key", () => {
    const first = runBootstrap();
    expect(first.exitCode, first.stderr).toBe(0);
    const content = readFileSync(file, "utf8");
    expect(content).toMatch(/ENCRYPTION_MASTER_KEY=[a-f0-9]{64}\n/);
    expect(content).toContain(`ACCEPTANCE_LOCAL_RUNNER_RECORD=${root}/acceptance/runner.json`);
    expect(statSync(file).mode & 0o777).toBe(0o600);
    expect(first.stdout).toBe("");
    expect(runBootstrap().exitCode).toBe(0);
    expect(readFileSync(file, "utf8")).toBe(content);
  });

  test("explicit missing file is not silently replaced", () => {
    env.AGENTSFLEET_LOCAL_ACCEPTANCE_ENV_FILE = file;
    expect(runBootstrap().exitCode).not.toBe(0);
    expect(existsSync(file)).toBe(false);
  });

  test("existing signed toolbox directory can be selected", () => {
    env.ACCEPTANCE_LOCAL_TOOLBOX_DIR = join(root, "verified toolbox");
    const result = runBootstrap();
    expect(result.exitCode, result.stderr).toBe(0);
    expect(readFileSync(file, "utf8")).toContain("verified\\ toolbox");
  });

  test("symlink cannot replace another environment", () => {
    const other = join(root, "other.env");
    writeFileSync(other, "keep this file\n");
    symlinkSync(other, file);
    expect(runBootstrap().exitCode).not.toBe(0);
    expect(readFileSync(other, "utf8")).toBe("keep this file\n");
  });

  test("interrupted creation does not overwrite its pending key", () => {
    const pending = join(root, "acceptance.env.new");
    writeFileSync(pending, "unfinished\n");
    expect(runBootstrap().exitCode).not.toBe(0);
    expect(readFileSync(pending, "utf8")).toBe("unfinished\n");
    expect(existsSync(file)).toBe(false);
  });

  test("existing configuration is kept without logging its contents", () => {
    writeFileSync(file, "ENCRYPTION_MASTER_KEY=preserve-private-value\n");
    chmodSync(file, 0o600);
    const result = runBootstrap();
    expect(result.exitCode, result.stderr).toBe(0);
    expect(readFileSync(file, "utf8")).toBe("ENCRYPTION_MASTER_KEY=preserve-private-value\n");
    expect(result.stdout + result.stderr).not.toContain("preserve-private-value");
  });

  test("existing database never gets a new encryption key", () => {
    env.EXISTING_DATABASE = "t";
    expect(runBootstrap().exitCode).not.toBe(0);
    expect(existsSync(file)).toBe(false);
    env.ENCRYPTION_MASTER_KEY = "original-private-value";
    const result = runBootstrap();
    expect(result.exitCode, result.stderr).toBe(0);
    expect(readFileSync(file, "utf8")).toContain("ENCRYPTION_MASTER_KEY=original-private-value");
    expect(result.stdout + result.stderr).not.toContain("original-private-value");
  });
});

describe("daemon environment file", () => {
  test("web keys reach bootstrap alone even when sourced from the machine environment", () => {
    const commands = [
      "set -euo pipefail", 'source "$1/deploy/local/bootstrap.sh"',
      'DEV_ROOT="$1"; LOCAL_ACCEPTANCE_STATE="$2"; LOCAL_DEV_ENV_FILE="$2/bootstrap.env"',
      'touch "$LOCAL_DEV_ENV_FILE"; DEV_URL=http://127.0.0.1; DEV_ID=wt_fixture',
      'LOCAL_ACCEPTANCE_RUNNER_STREAM_PORT=5342',
      'parallel_bootstrap_key=fixture_parallel; exa_bootstrap_key=fixture_exa',
      'bun() { [[ "$PARALLEL_API_KEY" == "$parallel_bootstrap_key" && "$EXA_API_KEY" == "$exa_bootstrap_key" ]]; }',
      'acceptance_platform',
      'acceptance_daemon_environment',
      'export PARALLEL_API_KEY=fixture_parallel EXA_API_KEY=fixture_exa',
      'source "$LOCAL_ACCEPTANCE_STATE/daemon.env"',
      '[[ -z "${PARALLEL_API_KEY+x}" && -z "${EXA_API_KEY+x}" ]]',
    ].join("\n");
    const result = Bun.spawnSync(["bash", "-c", commands, "--", ROOT, root], {
      stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: SHELL_TIMEOUT_MS,
    });
    expect(result.exitCode).toBe(0);
    expect(result.stdout.length).toBe(0);
    expect(result.stderr.length).toBe(0);
    expect(readFileSync(join(root, "daemon.env"), "utf8")).not.toContain("fixture_parallel");
  });
});

describe("local target", () => {
  test("remote bootstrap targets are refused before provisioning", () => {
    const local = "http://127.0.0.1:30999";
    expect(localTarget(local, local)).toBe(local);
    for (const target of ["https://api-dev.agentsfleet.net", "http://127.0.0.1:31000",
      `${local}/v1`, `${local}?remote=yes`, local.replace("127.0.0.1", "secret@127.0.0.1"), `${local}#fragment`]) {
      expect(() => localTarget(target, local)).toThrow(/loopback API/);
    }
    expect(() => localTarget("https://api-dev.agentsfleet.net", "https://api-dev.agentsfleet.net")).toThrow(/loopback API/);
  });

  test("platform sessions refuse a remote target before contacting Clerk", async () => {
    process.env.NEXT_PUBLIC_API_URL = "https://api-dev.agentsfleet.net";
    process.env.LOCAL_ACCEPTANCE_API = LOCAL_API;
    const fetch = spyOn(globalThis, "fetch").mockImplementation(fakeFetch(async () => {
      throw new Error("unexpected request");
    }));
    await expect(platformSession()).rejects.toThrow(/loopback API/);
    expect(fetch).not.toHaveBeenCalled();
  });
});

test("local bootstrap refreshes the platform fixture when the first session loses its grant", async () => {
  process.env.NEXT_PUBLIC_API_URL = LOCAL_API;
  process.env.LOCAL_ACCEPTANCE_API = LOCAL_API;
  process.env.LOCAL_ACCEPTANCE_NAMESPACE = "wt_1234abcd";
  process.env.CLERK_SECRET_KEY = "clerk-test-value";
  process.env.CLERK_WEBHOOK_SECRET = `whsec_${Buffer.alloc(32).toString("base64")}`;
  const workspaceId = "01900000-0000-7000-8000-0000000000a1";
  const systemWorkspaceId = "01900000-0000-7000-8000-0000000000a2";
  const metadata = { tenant_id: workspaceId, scopes: "workspace:admin" };
  const operations: string[] = [];
  let session = 0;

  spyOn(globalThis, "fetch").mockImplementation(fakeFetch(async (input, init) => {
    const url = new URL(String(input));
    const route = `${init?.method ?? "GET"} ${url.pathname}`;
    switch (route) {
      case "GET /v1/users": return Response.json([]);
      case "POST /v1/users": return Response.json({ id: "fixture-user" });
      case "GET /v1/users/fixture-user": return Response.json({ public_metadata: metadata });
      case "POST /v1/auth/identity-events/clerk":
        operations.push("replay");
        return Response.json({ workspace_id: workspaceId });
      case "PATCH /v1/users/fixture-user/metadata": {
        const body = JSON.parse(String(init?.body));
        expect(body.public_metadata.role).toBe("operator");
        expect(body.public_metadata.scopes.split(" ")).toContain("platform-key:read");
        operations.push("grant");
        return Response.json({});
      }
      case "POST /v1/sessions": return Response.json({ id: `fixture-session-${++session}` });
      case "POST /v1/sessions/fixture-session-1/tokens": return Response.json({ jwt: "missing-grant" });
      case "POST /v1/sessions/fixture-session-2/tokens": return Response.json({ jwt: "with-grant" });
      case "POST /v1/sessions/fixture-session-1/revoke":
        operations.push("revoke first session");
        return Response.json({});
      case "GET /v1/admin/platform-keys":
        operations.push("check platform keys");
        return new Headers(init?.headers).get("Authorization") === "Bearer with-grant"
          ? Response.json({ keys: [] }) : new Response(null, { status: 403 });
      case "GET /v1/tenants/me/workspaces": return Response.json({ items: [{ id: workspaceId, name: "personal", role: "owner" }] });
      case "POST /v1/workspaces": {
        const body = JSON.parse(String(init?.body));
        expect(body).toEqual({ name: "system" });
        operations.push("create system workspace");
        return Response.json({ workspace_id: systemWorkspaceId, name: "system", request_id: "req" });
      }
      default: throw new Error(`unexpected fixture request ${route}`);
    }
  }));

  const context = await platformSession();
  expect(context.sessionId).toBe("fixture-session-2");
  expect(context.primaryWorkspaceId).toBe(workspaceId);
  expect(context.workspaceId).toBe(systemWorkspaceId);
  expect(context.workspaceId).not.toBe(context.primaryWorkspaceId);
  expect(operations).toEqual(["replay", "grant", "check platform keys", "revoke first session", "replay", "grant", "check platform keys", "create system workspace"]);
});
