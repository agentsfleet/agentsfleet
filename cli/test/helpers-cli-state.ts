// These hooks change process.env for one test at a time. Parallel tests
// must inject a private state directory into runCli instead.
import type { TestStream } from "./helpers.ts";
import { afterEach, beforeEach } from "bun:test";
import fs from "node:fs/promises";
import { mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { Writable } from "node:stream";

import { saveCredentials, saveWorkspaces } from "../src/lib/state.ts";
import { STATE_DIR_ENV } from "../src/constants/env.ts";

const encodeJwtSegment = (value: Record<string, unknown>): string =>
  Buffer.from(JSON.stringify(value)).toString("base64url");

// A compact JWS shaped the way services/credentials.ts validates on load.
// Built dynamically from synthetic claims so no secret scanner mistakes it for a live credential.
export const FIXTURE_CREDENTIAL = [
  encodeJwtSegment({ alg: "RS256" }),
  encodeJwtSegment({ sub: "user_fixture" }),
  "fixture_sig",
].join(".");

const TMP_PREFIX = "agentsfleet-test-";

/**
 * The current process state-dir as an injectable env fragment, read at call
 * time because withFreshStateDir / withAuthedStateDir swap the directory per
 * case. Spread it into a runCli `io.env` so the injected environment reaches
 * the store pointing at the same directory the fixture seeded:
 * `env: { ...stateDirEnv(), AGENTSFLEET_API_URL: url }`.
 */
export function stateDirEnv(): NodeJS.ProcessEnv {
  return { [STATE_DIR_ENV]: process.env[STATE_DIR_ENV] };
}

/**
 * The environment every in-process runCli test injects: the current state
 * dir plus the case's own overrides. One call site per test instead of a
 * hand-spread `{ ...stateDirEnv(), … }` a test can forget — forgetting it
 * points the store at the operator's real `~/.config/agentsfleet`, which is
 * how a suite once overwrote a developer's live credentials.json. Throws
 * when no state dir is set at all (the setup preload or a fixture always
 * sets one), so a mis-ordered fixture fails loudly instead of escaping the
 * sandbox. Tests proving DIVERGENCE between injected and process
 * environments (injected-env.integration.test.ts) build their env by hand
 * on purpose.
 */
export function cliEnv(overrides: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const base = stateDirEnv();
  if (base[STATE_DIR_ENV] === undefined) {
    throw new Error(
      `cliEnv(): ${STATE_DIR_ENV} is unset — run under test/setup.ts or inside a state-dir fixture`,
    );
  }
  return { ...base, ...overrides };
}

export { makeBufferStream as bufferStream, type TestStream } from "./helpers.ts";

/** Discard-all writable stream — handy when a test only cares about return code or stderr. */
export function makeNoop(): TestStream {
  return new Writable({ write(_c, _e, cb) { cb(); } });
}

/**
 * Run `fn` inside an isolated, fresh AGENTSFLEET_STATE_DIR. The directory is
 * created empty (no credentials, no workspaces). Restores the previous
 * value of process.env.AGENTSFLEET_STATE_DIR + removes the temp dir on exit,
 * regardless of whether `fn` threw.
 */
export async function withFreshStateDir<T>(
  fn: (stateDir: string) => Promise<T>,
): Promise<T> {
  const previous = process.env[STATE_DIR_ENV];
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), TMP_PREFIX));
  process.env[STATE_DIR_ENV] = dir;
  try {
    return await fn(dir);
  } finally {
    if (previous === undefined) delete process.env[STATE_DIR_ENV];
    else process.env[STATE_DIR_ENV] = previous;
    await fs.rm(dir, { recursive: true, force: true });
  }
}

/**
 * Hook-scoped sibling of `withFreshStateDir`, for files that want the isolated
 * directory to span a whole describe block instead of one call. Registers
 * `beforeEach`/`afterEach` at the calling scope and returns an accessor for the
 * directory belonging to the running test.
 *
 *     const stateDir = useFreshStateDir();
 *     test("...", async () => { await Bun.write(`${stateDir()}/x.json`, "…"); });
 */
export function useFreshStateDir(): () => string {
  let dir = "";
  let previous: string | undefined;
  beforeEach(() => {
    previous = process.env[STATE_DIR_ENV];
    dir = mkdtempSync(path.join(os.tmpdir(), TMP_PREFIX));
    process.env[STATE_DIR_ENV] = dir;
  });
  afterEach(() => {
    if (previous === undefined) delete process.env[STATE_DIR_ENV];
    else process.env[STATE_DIR_ENV] = previous;
    rmSync(dir, { recursive: true, force: true });
  });
  return () => dir;
}

export interface AuthedStateDirOpts {
  workspaceId: string;
  workspaceName?: string;
  token?: string;
  apiUrl?: string | null;
}

/**
 * Like withFreshStateDir, but pre-seeds the dir so the auth guard passes
 * and workspace-scoped commands have a workspace context. Intended for
 * tests that want to drive an authed CLI invocation without going
 * through the login flow.
 */
export async function withAuthedStateDir<T>(
  opts: AuthedStateDirOpts,
  fn: (stateDir: string) => Promise<T>,
): Promise<T> {
  const {
    workspaceId,
    workspaceName = "test-ws",
    token = FIXTURE_CREDENTIAL,
    apiUrl = null,
  } = opts;
  return withFreshStateDir(async (dir) => {
    await saveCredentials(process.env, {
      token,
      refresh_token: null,
      expires_at: null,
      issuer: null,
      client_id: null,
      saved_at: Date.now(),
      api_url: apiUrl,
    });
    await saveWorkspaces(process.env, {
      current_workspace_id: workspaceId,
      items: [{ workspace_id: workspaceId, name: workspaceName, created_at: new Date().toISOString() }],
    });
    return await fn(dir);
  });
}
