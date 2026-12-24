// Hosted task checkpoint configuration, daemon restart ordering, and cleanup proofs.

import { describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, readFileSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { prepareBootstrapRestart } from "./bootstrap";
import { LocalBootstrapError } from "./bootstrap-vault";
import { CHECKPOINT_CONFIG_FILE, checkpointKeys, checkpointToml, configureCiCheckpoints, writeCheckpointConfig } from "./ci-checkpoints";
import { fakeRequest, FIXTURE_WORKSPACE, installHooks, root, ROOT, SECRET_BAG, SECRETS_PATH, SHELL_TIMEOUT_MS } from "./bootstrap.fixture";

installHooks();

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
      'ln -s "$3" "$LOCAL_ACCEPTANCE_STATE/ci-checkpoints.toml"',
      'set -a; source "$LOCAL_ACCEPTANCE_STATE/daemon.env"; set +a',
      '[[ -z "${AGENTSFLEET_CONFIG_FILE:-}" ]]',
      'rm "$LOCAL_ACCEPTANCE_STATE/ci-checkpoints.toml"',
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

  test("pass 1 writes ci-checkpoints.toml before persisting the system workspace and restarting the daemon", async () => {
    const envFile = join(root, "acceptance.env");
    await writeFile(envFile, "ENCRYPTION_MASTER_KEY=fixture\n", { mode: 0o600 });
    const fields: Record<string, string> = {"account-id": account, bucket: storage.bucket};
    const reads: string[] = [];
    const op = async ([, , ref]: string[]) => {
      const name = (ref ?? "").split("/").at(-1) ?? "";
      reads.push(name);
      return fields[name] ?? "";
    };

    const failOp = async () => { throw new Error("op unavailable"); };
    await expect(prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, undefined, { state: root, vault, op: failOp })).rejects.toThrow(/op unavailable/);
    expect(readFileSync(envFile, "utf8")).not.toContain("PLATFORM_ADMIN_WORKSPACE_ID");
    expect(existsSync(join(root, CHECKPOINT_CONFIG_FILE))).toBe(false);

    expect(await prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, undefined, { state: root, vault, op })).toBe(true);
    const configPath = join(root, CHECKPOINT_CONFIG_FILE);
    expect(statSync(configPath).mode & 0o777).toBe(0o600);
    expect(Bun.TOML.parse(readFileSync(configPath, "utf8"))).toEqual({checkpoint: {storage}});
    expect(readFileSync(envFile, "utf8")).toContain(`PLATFORM_ADMIN_WORKSPACE_ID=${FIXTURE_WORKSPACE}`);

    expect(await prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE, { state: root, vault, op })).toBe(false);
    expect(reads).toEqual(["account-id", "bucket"]);

    const retryEnv = join(root, "retry.env");
    await writeFile(retryEnv, "ENCRYPTION_MASTER_KEY=fixture\n", { mode: 0o600 });
    expect(await prepareBootstrapRestart(retryEnv, FIXTURE_WORKSPACE, undefined, { state: root, vault, op })).toBe(true);
    expect(reads).toEqual(["account-id", "bucket"]);
    expect(readFileSync(retryEnv, "utf8")).toContain(`PLATFORM_ADMIN_WORKSPACE_ID=${FIXTURE_WORKSPACE}`);
  });

  test("prepareBootstrapRestart handles omitted checkpoints and reused workspaces missing ci-checkpoints.toml", async () => {
    const plainEnv = join(root, "plain.env");
    await writeFile(plainEnv, "ENCRYPTION_MASTER_KEY=fixture\n", { mode: 0o600 });
    expect(await prepareBootstrapRestart(plainEnv, FIXTURE_WORKSPACE, undefined)).toBe(true);
    expect(readFileSync(plainEnv, "utf8")).toContain(`PLATFORM_ADMIN_WORKSPACE_ID=${FIXTURE_WORKSPACE}`);
    expect(await prepareBootstrapRestart(plainEnv, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE)).toBe(false);

    const envFile = join(root, "acceptance.env");
    await writeFile(envFile, `PLATFORM_ADMIN_WORKSPACE_ID=${FIXTURE_WORKSPACE}\n`, { mode: 0o600 });
    const fields: Record<string, string> = {"account-id": account, bucket: storage.bucket};
    const reads: string[] = [];
    const op = async ([, , ref]: string[]) => {
      const name = (ref ?? "").split("/").at(-1) ?? "";
      reads.push(name);
      return fields[name] ?? "";
    };

    await expectBootstrapError(
      prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, "other-workspace", { state: root, vault, op }),
      /platform workspace/,
    );
    expect(reads).toEqual([]);

    expect(await prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE, { state: root, vault, op })).toBe(true);
    expect(reads).toEqual(["account-id", "bucket"]);
  });

  test("checkpoint config writes atomically over valid 0600 files and refuses symlinks, directories, or loose modes", async () => {
    const configPath = await writeCheckpointConfig(root, storage);
    const updated = { ...storage, bucket: "test-ci-updated" };
    await writeCheckpointConfig(root, updated);
    expect(statSync(configPath).mode & 0o777).toBe(0o600);
    expect(Bun.TOML.parse(readFileSync(configPath, "utf8"))).toEqual({checkpoint: {storage: updated}});

    const envFile = join(root, "acceptance.env");
    await writeFile(envFile, `PLATFORM_ADMIN_WORKSPACE_ID=${FIXTURE_WORKSPACE}\n`, { mode: 0o600 });
    let opCalls = 0;
    const op = async () => { opCalls += 1; return ""; };

    chmodSync(configPath, 0o644);
    await expectBootstrapError(writeCheckpointConfig(root, storage), /private, owned regular file/);
    await expectBootstrapError(prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE, { state: root, vault, op }), /private, owned regular file/);
    await expectBootstrapError(prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, undefined, { state: root, vault, op }), /private, owned regular file/);

    const symlinkDir = join(root, "symlink-case");
    mkdirSync(symlinkDir);
    writeFileSync(join(root, "target.toml"), "keep\n");
    symlinkSync(join(root, "target.toml"), join(symlinkDir, CHECKPOINT_CONFIG_FILE));
    await expectBootstrapError(prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, FIXTURE_WORKSPACE, { state: symlinkDir, vault, op }), /private, owned regular file/);

    const danglingDir = join(root, "dangling-case");
    mkdirSync(danglingDir);
    symlinkSync(join(root, "missing.toml"), join(danglingDir, CHECKPOINT_CONFIG_FILE));
    await expectBootstrapError(prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, undefined, { state: danglingDir, vault, op }), /private, owned regular file/);

    const dirCase = join(root, "dir-case");
    mkdirSync(join(dirCase, CHECKPOINT_CONFIG_FILE), { recursive: true });
    await expectBootstrapError(prepareBootstrapRestart(envFile, FIXTURE_WORKSPACE, undefined, { state: dirCase, vault, op }), /private, owned regular file/);
    expect(opCalls).toBe(0);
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

async function expectBootstrapError(promise: Promise<unknown>, pattern: RegExp): Promise<void> {
  let caught: unknown;
  try { await promise; } catch (error) { caught = error; }
  expect(caught).toBeInstanceOf(LocalBootstrapError);
  if (caught instanceof LocalBootstrapError) expect(caught.message).toMatch(pattern);
}
