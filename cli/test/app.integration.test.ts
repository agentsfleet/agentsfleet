import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { saveCredentials, saveWorkspaces } from "../src/lib/state.ts";
import {
  bufferStream,
  FIXTURE_CREDENTIAL,
  withAuthedStateDir,
  withFreshStateDir,
  cliEnv,
} from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const WS_ID = "01900000-0000-7000-8000-000000c011ec";
const authedScope = <T>(fn: () => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_connector" }, fn);

describe("connector commands", () => {
  test("an unconfigured connector shows the administrator action without requesting connection details", async () => {
    await authedScope(async () => {
      const listPath = `/v1/tenants/me/apps`;
      await withMockApi({ [`GET ${listPath}`]: () => jsonResponse(200, [
        { id: "slack", configured: false, connected: false },
      ]) }, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(["apps", "show", "slack", "--workspace", WS_ID], {
          stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
        });
        expect(code).toBe(0);
        expect(out.read()).toContain("unconfigured");
        expect(out.read()).toContain("platform administrator");
        expect(calls.map(call => `${call.method} ${call.path}`)).toEqual([`GET ${listPath}`]);
      });
    });
  });

  test("a connected app that takes no new apps shows its connection details", async () => {
    await authedScope(async () => {
      const listPath = `/v1/tenants/me/apps`;
      await withMockApi({
        [`GET ${listPath}`]: () => jsonResponse(200, [{ id: "slack", configured: false, connected: true }]),
        [`GET ${listPath}/slack`]: () => jsonResponse(200, { status: "connected", label: "Release team" }),
      }, async (apiUrl) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(["apps", "show", "slack", "--workspace", WS_ID, "--json"], {
          stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
        });
        expect(code).toBe(0);
        expect(JSON.parse(out.read())).toMatchObject({ state: "connected", details: { label: "Release team" } });
      });
    });
  });

  test("`connector list` prints configured and connected state", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/tenants/me/apps`]: () =>
          jsonResponse(200, [
            {
              id: "slack",
              archetype: "oauth2",
              display_name: "Slack",
              configured: false,
              connected: false,
            },
            {
              id: "github",
              archetype: "app_install",
              display_name: "GitHub",
              configured: true,
              connected: true,
            },
            {
              id: "linear",
              archetype: "oauth2",
              display_name: "Linear",
              configured: true,
              connected: false,
            },
          ]),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "list", "--workspace", WS_ID],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );

        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain("slack");
        expect(text).toContain("unconfigured");
        expect(text).toContain("platform administrator");
        expect(text).toContain("github");
        expect(text).toContain("configured");
        expect(text).toContain("connected");
        expect(text).toContain("linear");
        expect(text).toContain("not_connected");
        expect(text).toMatch(/Connect linear/i);
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `GET /v1/tenants/me/apps`,
        ]);
      });
    });
  });

  test("`connector show <provider>` prints primitive status fields", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/tenants/me/apps`]: () =>
          jsonResponse(200, [{ id: "slack", configured: true, connected: true }]),
        [`GET /v1/tenants/me/apps/slack`]: () =>
          jsonResponse(200, {
            status: "connected",
            team: "agentsfleet\u001b[31m-dev",
            nested: { ignored: true },
          }),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "show", "slack", "--workspace", WS_ID],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );

        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain("provider");
        expect(text).toContain("slack");
        expect(text).toContain("state");
        expect(text).toContain("connected");
        expect(text).toContain("agentsfleet[31m-dev");
        expect(text).not.toContain("\u001b");
        expect(text).not.toContain("ignored");
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `GET /v1/tenants/me/apps`,
          `GET /v1/tenants/me/apps/slack`,
        ]);
      });
    });
  });

  test("`connector show --json` preserves raw backend strings for machines", async () => {
    await authedScope(async () => {
      const rawTeam = "agentsfleet\u001b[31m-dev";
      const routes: MockRoutes = {
        [`GET /v1/tenants/me/apps`]: () =>
          jsonResponse(200, [{ id: "slack", configured: true, connected: true }]),
        [`GET /v1/tenants/me/apps/slack`]: () =>
          jsonResponse(200, { status: "connected", team: rawTeam }),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "show", "slack", "--workspace", WS_ID, "--json"],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );

        expect(code).toBe(0);
        expect(JSON.parse(out.read())).toEqual({
          provider: "slack",
          display_name: "",
          archetype: "",
          state: "connected",
          details: { status: "connected", team: rawTeam },
        });
        expect(err.read()).toBe("");
      });
    });
  });

  test("invalid connector provider fails before any API request", async () => {
    await authedScope(async () => {
      await withMockApi({}, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "show", "Slack/Bad", "--workspace", WS_ID],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );

        expect(code).not.toBe(0);
        expect(`${out.read()}\n${err.read()}`).toContain("provider must be lowercase");
        expect(calls).toEqual([]);
      });
    });
  });

  test("a provider of any length is looked up in the server's own list", async () => {
    const provider = "a".repeat(65);
    await authedScope(async () => {
      await withMockApi({ "GET /v1/tenants/me/apps": () => jsonResponse(200, []) }, async (apiUrl, calls) => {
        const err = bufferStream();
        const code = await runCli(["apps", "show", provider],
          { stdout: bufferStream().stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) });
        expect(code).not.toBe(0);
        expect(calls).toHaveLength(1);
        expect(err.read()).toContain(`unknown app provider: ${provider}`);
      });
    });
  });

  test("app list works at org level without a selected workspace", async () => {
    await withFreshStateDir(async () => {
      await saveCredentials(process.env, {
        token: FIXTURE_CREDENTIAL,
        refresh_token: null,
        expires_at: null,
        issuer: null,
        client_id: null,
        saved_at: Date.now(),
        api_url: null,
      });
      await saveWorkspaces(process.env, { current_workspace_id: null, items: [] });
      await withMockApi({
        "GET /v1/tenants/me/apps": () =>
          jsonResponse(200, [{ id: "github", configured: true, connected: true }]),
      }, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "list", "--json"],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );

        expect(code).toBe(0);
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          "GET /v1/tenants/me/apps",
        ]);
      });
    });
  });

  test("disconnected connector show succeeds with a next action", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/tenants/me/apps`]: () =>
          jsonResponse(200, [{ id: "github", configured: true, connected: false }]),
        [`GET /v1/tenants/me/apps/github`]: () =>
          jsonResponse(200, { status: "not_connected" }),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "show", "github", "--workspace", WS_ID, "--json"],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        expect(JSON.parse(out.read())).toMatchObject({
          provider: "github",
          state: "not_connected",
          hint: expect.stringContaining("Connect github"),
        });
        expect(err.read()).toBe("");
      });
    });
  });

  test("connector API failure is structured and non-zero", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/tenants/me/apps`]: () =>
          jsonResponse(500, { error_code: "UZ-INTERNAL-002", detail: "Database error" }),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["apps", "list", "--workspace", WS_ID, "--json"],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).not.toBe(0);
        expect(err.read()).toContain("UZ-INTERNAL-002");
        expect(out.read()).toBe("");
      });
    });
  });
});
