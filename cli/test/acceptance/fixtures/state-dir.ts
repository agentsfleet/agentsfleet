/**
 * Stubbed `AGENTSFLEET_STATE_DIR` for tests that need the CLI's auth-guard
 * and workspace-context layers to pass WITHOUT hitting a real API.
 *
 * The token is a well-formed compact OIDC JWS (`header.payload.sig`) because
 * the credential service validates that shape on load and reads anything else
 * as logged out. The workspace is a deterministic stub id. Per-call: each
 * invocation gets its own tmpdir, cleaned up by the returned `cleanup` callback.
 *
 * Use cases:
 *   - unknown-subcommand sweep: needs to reach the per-group dispatcher,
 *     which is guarded by auth + workspace-context resolution. The
 *     dispatcher's "unknown action" branch fires BEFORE any fetch, so
 *     `AGENTSFLEET_API_URL=http://127.0.0.1:1` plus this stub yields the
 *     expected stem without touching the network.
 */

import fs from "node:fs/promises";
import { mkdtempSync } from "node:fs";
import os from "node:os";
import path from "node:path";
// Built dynamically from synthetic claims so no secret scanner mistakes this
// acceptance stub for a live credential.
export const STUB_TOKEN = [
  Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
  Buffer.from(JSON.stringify({ sub: "user_acceptance_stub" })).toString("base64url"),
  "acceptance_stub_sig",
].join(".");

export interface StubbedStateDirOptions {
  readonly workspaceId?: string;
  readonly workspaceName?: string;
  readonly token?: string;
  readonly apiUrl?: string | null;
}

export interface StubbedStateDir {
  readonly dir: string;
  readonly workspaceId: string;
  cleanup(): Promise<void>;
}

/**
 * The inverse of `makeStubbedStateDir`: a state directory with no
 * `credentials.json` and no `workspaces.json`, so the CLI resolves as
 * genuinely logged out.
 *
 * Needed because `composeEnv` passes the real `HOME` through to the spawned
 * binary. Without an explicit `AGENTSFLEET_STATE_DIR` the CLI falls back to
 * `~/.config/agentsfleet` (`src/lib/state.ts` `resolveStatePaths`), so every
 * "not authenticated" assertion silently depends on whether whoever runs the
 * suite happens to be logged in. Continuous Integration (CI) has no such
 * directory and passed regardless; a developer machine with a real login
 * failed the same tests.
 *
 * Synchronous so a module-level const can seed the sync `emptyEnv()` helpers.
 * The directory stays empty, so there is nothing to clean but the tmpdir entry
 * itself, which the operating system reclaims.
 */
export function makeEmptyStateDirSync(): string {
  return mkdtempSync(path.join(os.tmpdir(), "agentsfleet-empty-"));
}

export async function makeStubbedStateDir(opts?: StubbedStateDirOptions): Promise<StubbedStateDir> {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-accept-"));
  const credsPath = path.join(dir, "credentials.json");
  const workspacesPath = path.join(dir, "workspaces.json");
  const workspaceId = opts?.workspaceId ?? "ws_acceptance_stub";
  const workspaceName = opts?.workspaceName ?? "acceptance-stub";

  await fs.writeFile(
    credsPath,
    JSON.stringify({
      token: opts?.token ?? STUB_TOKEN,
      refresh_token: null,
      expires_at: null,
      issuer: null,
      client_id: null,
      saved_at: Date.now(),
      api_url: opts?.apiUrl ?? null,
    }),
    { mode: 0o600 },
  );

  await fs.writeFile(
    workspacesPath,
    JSON.stringify({
      current_workspace_id: workspaceId,
      items: [{ workspace_id: workspaceId, name: workspaceName, created_at: new Date().toISOString() }],
    }),
  );

  return {
    dir,
    workspaceId,
    cleanup: () => fs.rm(dir, { recursive: true, force: true }),
  };
}
