import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const FLEET_ID = "01900000-0000-7000-8000-0000007670f7";
const RESTRICTION_ID = "01900000-0000-7000-8000-000000067a01";
const REPO_ID = "01900000-0000-7000-8000-00000007e901";

const authedScope = <T>(fn: (stateDir: string) => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_access" }, fn);

describe("fleet access and repos commands", () => {
  test("`fleet access list --fleet <id>` GETs effective access and prints the table", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access`]: () =>
          jsonResponse(200, {
            items: [
              {
                restriction_id: null,
                namespace: "vault",
                resource_type: "app",
                name: "github",
                label: "GitHub",
                host: "api.github.com",
                status: "allowed",
                pending_gate_id: null,
                restricted_at: null,
              },
              {
                restriction_id: RESTRICTION_ID,
                namespace: "vault",
                resource_type: "secret",
                name: "sentry",
                label: "sentry",
                host: "sentry.io",
                status: "restricted",
                pending_gate_id: null,
                restricted_at: "2023-11-14T22:13:20.5Z",
              },
            ],
          }),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["fleet", "access", "list", "--fleet", FLEET_ID],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain("github");
        expect(text).toContain("app");
        expect(text).toContain("allowed");
        expect(text).toContain("sentry");
        expect(text).toContain("secret");
        expect(text).toContain("restricted");
        expect(text).toContain(RESTRICTION_ID);
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access`,
        ]);
      });
    });
  });

  test("`fleet access list` shows entries in JSON mode verbatim and renders malformed timestamps as —", async () => {
    await authedScope(async () => {
      const item = {
        restriction_id: RESTRICTION_ID,
        namespace: "vault",
        resource_type: "secret",
        name: "sentry",
        label: "sentry",
        host: "sentry.io",
        status: "restricted",
        pending_gate_id: null,
        restricted_at: "not-an-instant",
      };
      const path = `GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access`;
      await withMockApi({ [path]: () => jsonResponse(200, { items: [item] }) }, async (apiUrl) => {
        for (const flags of [[], ["--json"]]) {
          const out = bufferStream();
          const code = await runCli(["fleet", "access", "list", "--fleet", FLEET_ID, ...flags], {
            stdout: out.stream,
            stderr: bufferStream().stream,
            env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
          });
          expect(code).toBe(0);
          if (flags.length) {
            expect(JSON.parse(out.read()).items).toEqual([item]);
          } else {
            const text = out.read();
            expect(text).toContain(RESTRICTION_ID);
            expect(text).toContain("—");
            expect(text).not.toContain("not-an-instant");
          }
        }
      });
    });
  });

  test("`fleet access restrict <name> --fleet <id>` POSTs a restriction", async () => {
    await authedScope(async () => {
      let receivedBody: unknown = null;
      const routes: MockRoutes = {
        [`POST /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access-restrictions`]: (_req, _url, body) => {
          receivedBody = body ? JSON.parse(body) : null;
          return jsonResponse(201, {
            id: RESTRICTION_ID,
            namespace: "vault",
            name: "github",
            created_at: "2026-12-23T00:00:00Z",
          });
        },
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const code = await runCli(
          ["fleet", "access", "restrict", "github", "--fleet", FLEET_ID],
          { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        expect(out.read()).toContain(RESTRICTION_ID);
        expect(out.read()).toContain("from the fleet's next run");
        expect(receivedBody).toEqual({ namespace: "vault", name: "github" });
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `POST /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access-restrictions`,
        ]);
      });
    });
  });

  test("`fleet access allow <restriction_id> --fleet <id>` DELETEs the restriction", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`DELETE /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access-restrictions/${RESTRICTION_ID}`]:
          () => jsonResponse(204, {}),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const code = await runCli(
          ["fleet", "access", "allow", RESTRICTION_ID, "--fleet", FLEET_ID],
          { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain(RESTRICTION_ID);
        expect(text).toContain("from the fleet's next run");
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `DELETE /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/access-restrictions/${RESTRICTION_ID}`,
        ]);
      });
    });
  });

  test("`fleet repos list|add|remove` manages checkout repositories", async () => {
    await authedScope(async () => {
      let postedBody: unknown = null;
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/repositories`]: () =>
          jsonResponse(200, {
            items: [
              {
                id: REPO_ID,
                provider: "github",
                repository: "acme/widget",
                base_branch: "main",
                created_at: "2026-12-23T00:00:00Z",
              },
            ],
          }),
        [`POST /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/repositories`]: (_req, _url, body) => {
          postedBody = body ? JSON.parse(body) : null;
          return jsonResponse(201, {
            id: REPO_ID,
            provider: "gitlab",
            repository: "group/service",
            base_branch: "develop",
            created_at: "2026-12-23T00:00:00Z",
          });
        },
        [`DELETE /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/repositories/${REPO_ID}`]: () =>
          jsonResponse(204, {}),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const listOut = bufferStream();
        expect(
          await runCli(["fleet", "repos", "list", "--fleet", FLEET_ID], {
            stdout: listOut.stream,
            stderr: bufferStream().stream,
            env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
          }),
        ).toBe(0);
        expect(listOut.read()).toContain("acme/widget");

        const addOut = bufferStream();
        expect(
          await runCli(
            ["fleet", "repos", "add", "group/service", "--fleet", FLEET_ID, "--provider", "gitlab", "--base", "develop"],
            { stdout: addOut.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
          ),
        ).toBe(0);
        expect(postedBody).toEqual({
          provider: "gitlab",
          repository: "group/service",
          base_branch: "develop",
        });

        const rmOut = bufferStream();
        expect(
          await runCli(["fleet", "repos", "remove", REPO_ID, "--fleet", FLEET_ID], {
            stdout: rmOut.stream,
            stderr: bufferStream().stream,
            env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
          }),
        ).toBe(0);
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/repositories`,
          `POST /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/repositories`,
          `DELETE /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/repositories/${REPO_ID}`,
        ]);
      });
    });
  });
});
