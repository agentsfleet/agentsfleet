// The acceptance and daemon environment files, hosted task checkpoints, the local target, the app list and the platform fixture refresh.

import { beforeEach, describe, expect, spyOn, test } from "bun:test";
import { chmodSync, existsSync, readFileSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { localTarget, platformSession, publishApps } from "./bootstrap";
import { checkpointKeys, checkpointToml, configureCiCheckpoints } from "./ci-checkpoints";
import { fakeFetch, fakeRequest, FIXTURE_WORKSPACE, installHooks, LOCAL_API, root, ROOT, SCRIPT, SECRET_BAG, SECRETS_PATH, SHELL_TIMEOUT_MS } from "./bootstrap.fixture";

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

describe("hosted task checkpoints", () => {
  const vault = "test-dev-vault";
  const account = "a".repeat(32);
  const storage = {endpoint: `https://${account}.r2.cloudflarestorage.com`, bucket: "test-ci", credential_name: "storage-r2-ci"};

  test("the platform workspace owns the access pair while the daemon TOML contains only its location", async () => {
    const key = crypto.randomUUID();
    const secret = crypto.randomUUID();
    const fields: Record<string, string> = {"account-id": account, bucket: storage.bucket, "access-key-id": key, "secret-access-key": secret};
    const bags = new Map<string, unknown>();
    const reads: string[] = [];
    const op = async ([command, option, ref]: string[]) => {
      expect([command, option]).toEqual(["read", "--no-newline"]);
      const prefix = `op://${vault}/cloudflare-r2-ci/`;
      expect(ref?.startsWith(prefix)).toBe(true);
      const name = (ref ?? "").slice(prefix.length);
      reads.push(name);
      return fields[name] ?? "";
    };
    const request = fakeRequest((method, path, body) => {
      expect(path).toBe(SECRETS_PATH);
      if (method === "GET") return {secrets: [...bags.keys()].map(name => ({name}))};
      expect(method).toBe("POST");
      const bag = SECRET_BAG.parse(body);
      bags.set(bag.name, bag.data);
      return {};
    });
    await expect(configureCiCheckpoints(request, FIXTURE_WORKSPACE, "another", op, vault)).rejects.toThrow(/platform workspace/);
    expect(reads).toEqual([]);
    const config = checkpointToml(await configureCiCheckpoints(request, FIXTURE_WORKSPACE, undefined, op, vault));
    expect(Bun.TOML.parse(config)).toEqual({checkpoint: {storage}});
    expect(config).not.toContain(key);
    expect(config).not.toContain(secret);
    expect(bags.get(storage.credential_name)).toEqual({access_key_id: key, secret_access_key: secret});
    await configureCiCheckpoints(request, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE, op, vault);
    expect(reads).toEqual(["account-id", "bucket", "access-key-id", "secret-access-key", "account-id", "bucket"]);
  });

  test("the daemon loads hosted storage only on the restart after the vault has been seeded", async () => {
    const config = join(root, "ci-checkpoints.toml");
    await writeFile(join(root, "bootstrap.env"), "");
    const shell = [
      "set -euo pipefail", 'source "$1/deploy/local/bootstrap.sh"',
      'LOCAL_ACCEPTANCE_STATE="$2"; LOCAL_DEV_ENV_FILE="$2/bootstrap.env"; LOCAL_ACCEPTANCE_RUNNER_STREAM_PORT=5342',
      'unset AGENTSFLEET_CONFIG_FILE; ACCEPTANCE_CI_CHECKPOINT_VAULT=test-dev-vault',
      'acceptance_daemon_environment',
      // dev_load_environment sources this file with automatic export on each launch.
      'set -a; source "$LOCAL_ACCEPTANCE_STATE/daemon.env"; set +a',
      '[[ -z "${AGENTSFLEET_CONFIG_FILE:-}" ]]',
      'mv "$3" "$LOCAL_ACCEPTANCE_STATE/ci-checkpoints.toml"',
      'set -a; source "$LOCAL_ACCEPTANCE_STATE/daemon.env"; set +a',
      "bash -c 'test -r \"$AGENTSFLEET_CONFIG_FILE\"'",
      'printf "%s" "$AGENTSFLEET_CONFIG_FILE"',
    ].join("\n");
    const pending = join(root, "pending.toml");
    await writeFile(pending, checkpointToml(storage));
    const result = Bun.spawnSync(["bash", "-c", shell, "--", ROOT, root, pending], {
      stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: SHELL_TIMEOUT_MS,
    });
    expect(result.exitCode, result.stderr.toString()).toBe(0);
    expect(result.stdout.toString()).toBe(config);
    expect(Bun.TOML.parse(await readFile(config, "utf8"))).toEqual({checkpoint: {storage}});
  });

  test("cleanup names exact objects from this job and refuses malformed IDs and different buckets", () => {
    const row = {workspace_id: Bun.randomUUIDv7(), object_id: Bun.randomUUIDv7(),
      bucket_reference: createHash("sha256").update(`${storage.endpoint}/${storage.bucket}`).digest("hex")};
    expect(checkpointKeys([row], storage)).toEqual([`workspaces/${row.workspace_id}/objects/${row.object_id}`]);
    expect(checkpointKeys([], storage)).toEqual([]);
    expect(() => checkpointKeys([{...row, object_id: "../"}], storage)).toThrow();
    expect(() => checkpointKeys([row, {...row, bucket_reference: "another"}], storage)).toThrow(/another bucket/);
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

test("the app list goes to this worktree's own database, and a failure stops the bootstrap", async () => {
  process.env.AGENTSFLEET_PG_HOST_PORT = "10016";
  process.env.PATH = `${root}:${process.env.PATH}`;
  await writeFile(join(root, "bun"), '#!/bin/sh\nprintf "%s\\n" "$DATABASE_URL" "$@" >"$0.calls"\n', { mode: 0o755 });
  await publishApps("wt_1234abcd");
  const [address, script, ...flags] = (await readFile(join(root, "bun.calls"), "utf8")).trimEnd().split("\n");
  expect([address, ...flags]).toEqual(["postgres://agentsfleet:agentsfleet@127.0.0.1:10016/dev_wt_1234abcd?sslmode=disable", "--apply"]);
  expect(existsSync(script ?? "")).toBe(true);
  await writeFile(join(root, "bun"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  await expect(publishApps("wt_1234abcd")).rejects.toThrow("the app list could not be published");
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
