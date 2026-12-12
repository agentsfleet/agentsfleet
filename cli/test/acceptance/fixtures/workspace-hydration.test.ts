import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import { hydrateWorkspacesForToken } from "./workspace-hydration.ts";

const API_URL = "https://api.test";
const SESSION_TOKEN = [
  Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
  Buffer.from(JSON.stringify({ sub: "user_fixture" })).toString("base64url"),
  "fixture_sig",
].join(".");
const TENANT_ID = "tenant_fixture";
const WORKSPACE_ID = "workspace_fixture";
const WORKSPACE_NAME = "Fixture workspace";
const JOINED_WORKSPACE_ID = "workspace_joined";
const OTHER_TENANT_ID = "tenant_other";
const CREATED_AT = "2026-07-27T17:06:40Z";

let originalFetch: typeof globalThis.fetch;
let stateDir = "";

function installResponses(...bodies: ReadonlyArray<unknown>): void {
  let index = 0;
  globalThis.fetch = Object.assign(
    async (): Promise<Response> => Response.json(bodies[index++] ?? {}),
    { preconnect: originalFetch.preconnect },
  );
}

beforeEach(async () => {
  originalFetch = globalThis.fetch;
  stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "agentsfleet-hydration-"));
});

afterEach(async () => {
  globalThis.fetch = originalFetch;
  await fs.rm(stateDir, { recursive: true, force: true });
});

describe("workspace fixture hydration", () => {
  it("persists tenant identity with the normalized workspace list and OIDC token", async () => {
    installResponses({
      tenant_id: TENANT_ID,
      items: [{
        workspace_id: WORKSPACE_ID,
        name: WORKSPACE_NAME,
        created_at: CREATED_AT,
      }],
    });

    await hydrateWorkspacesForToken({
      apiUrl: API_URL,
      token: SESSION_TOKEN,
      stateDir,
    });

    const persisted = JSON.parse(
      await fs.readFile(path.join(stateDir, "workspaces.json"), "utf8"),
    ) as Record<string, unknown>;
    expect(persisted.tenant_id).toBe(TENANT_ID);
    expect(persisted.current_workspace_id).toBe(WORKSPACE_ID);

    const credentials = JSON.parse(
      await fs.readFile(path.join(stateDir, "credentials.json"), "utf8"),
    ) as Record<string, unknown>;
    expect(credentials.token).toBe(SESSION_TOKEN);
    expect(credentials.api_url).toBe(API_URL);
  });

  it("makes the person's own workspace current when a joined one sorts first", async () => {
    installResponses({
      tenant_id: TENANT_ID,
      items: [
        { id: JOINED_WORKSPACE_ID, name: "joined", created_at: CREATED_AT, account: { tenant_id: OTHER_TENANT_ID } },
        { id: WORKSPACE_ID, name: WORKSPACE_NAME, created_at: CREATED_AT, account: { tenant_id: TENANT_ID } },
      ],
    });

    const hydrated = await hydrateWorkspacesForToken({ apiUrl: API_URL, token: SESSION_TOKEN, stateDir });

    const persisted = JSON.parse(
      await fs.readFile(path.join(stateDir, "workspaces.json"), "utf8"),
    ) as Record<string, unknown>;
    expect(persisted.current_workspace_id).toBe(WORKSPACE_ID);
    expect(hydrated.workspaces.map((workspace) => workspace.workspace_id)).toEqual([JOINED_WORKSPACE_ID, WORKSPACE_ID]);
  });

  it("refuses a workspace response without tenant identity", async () => {
    installResponses({
      items: [{ workspace_id: WORKSPACE_ID, name: WORKSPACE_NAME }],
    });

    await expect(hydrateWorkspacesForToken({
      apiUrl: API_URL,
      token: SESSION_TOKEN,
      stateDir,
    })).rejects.toThrow("response missing tenant_id");
  });
});
