// Integration tests for `secret show`, `secret delete`, --json modes,
// and human-mode list rows. The baseline add/list happy paths are in
// secrets.integration.test.ts. Validation error branches that cannot be
// reached through the CLI parser live in fleet-secret-errors.unit.test.ts.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const WS_ID = "ws_cred_ext_test";
const authedScope = <T>(fn: (stateDir: string) => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_cred_ext" }, fn);

const run = (routes: MockRoutes, args: ReadonlyArray<string>) =>
  authedScope(() =>
    withMockApi(routes, async (apiUrl, calls) => {
      const out = bufferStream();
      const err = bufferStream();
      const code = await runCli([...args], {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
      });
      return { code, out: out.read(), err: err.read(), calls };
    }),
  );

// ---------------------------------------------------------------------------
// secret show
// ---------------------------------------------------------------------------

describe("secret show", () => {
  test.each([
    {
      label: "prints existence confirmation when secret is found (human mode)",
      args: ["secrets", "show", "github"],
      secrets: [{ name: "github", created_at: "2023-11-14T22:13:20Z" }],
      check: (out: string, calls: ReadonlyArray<{ method: string; path: string }>) => {
        expect(out).toMatch(/exists/i);
        expect(out).toContain("github");
        expect(out).toContain("2023-11-14T22:13:20Z");
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `GET /v1/workspaces/${WS_ID}/secrets`,
        ]);
      },
    },
    {
      label: "prints JSON payload when secret is found (--json mode)",
      args: ["secrets", "show", "slack", "--json"],
      secrets: [{ name: "slack", created_at: "2023-11-14T22:13:21Z" }],
      check: (out: string) => {
        const parsed = JSON.parse(out) as { name?: string; exists?: boolean; created_at?: string };
        expect(parsed).toEqual({ name: "slack", exists: true, created_at: "2023-11-14T22:13:21Z" });
      },
    },
    {
      label: "show with null created_at omits the dim created_at line (human mode)",
      args: ["secrets", "show", "bare"],
      secrets: [{ name: "bare", created_at: null }],
      check: (out: string) => {
        expect(out).toMatch(/exists/i);
        expect(out).not.toContain("created_at:");
      },
    },
  ])("$label", async ({ args, secrets, check }) => {
    const { code, out, calls } = await run(
      { [`GET /v1/workspaces/${WS_ID}/secrets`]: () => jsonResponse(200, { secrets }) },
      args,
    );
    expect(code).toBe(0);
    check(out, calls);
  });

  test.each([
    {
      label: "returns non-zero and prints not-found message when secret is missing (human mode)",
      args: ["secrets", "show", "missing-key"],
      check: (out: string, err: string) => {
        expect(out + err).toMatch(/not found/i);
      },
    },
    {
      label: "returns non-zero and emits JSON exists:false when secret is missing (--json mode)",
      args: ["secrets", "show", "missing-key", "--json"],
      check: (out: string) => {
        const parsed = JSON.parse(out) as { name?: string; exists?: boolean };
        expect(parsed).toEqual({ name: "missing-key", exists: false });
      },
    },
  ])("$label", async ({ args, check }) => {
    const { code, out, err } = await run(
      { [`GET /v1/workspaces/${WS_ID}/secrets`]: () => jsonResponse(200, { secrets: [] }) },
      args,
    );
    expect(code).not.toBe(0);
    check(out, err);
  });
});

// ---------------------------------------------------------------------------
// secret delete
// ---------------------------------------------------------------------------

describe("secret delete", () => {
  test.each([
    {
      label: "DELETEs the named secret and confirms removal (human mode)",
      name: "github",
      args: ["secrets", "delete", "github"],
      check: (out: string, calls: ReadonlyArray<{ method: string; path: string }>) => {
        expect(out).toMatch(/removed/i);
        expect(out).toContain("github");
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `DELETE /v1/workspaces/${WS_ID}/secrets/github`,
        ]);
      },
    },
    {
      label: "DELETEs and prints JSON status when --json flag is passed",
      name: "slack",
      args: ["secrets", "delete", "slack", "--json"],
      check: (out: string) => {
        const parsed = JSON.parse(out) as { status?: string; name?: string };
        expect(parsed).toEqual({ status: "deleted", name: "slack" });
      },
    },
  ])("$label", async ({ name, args, check }) => {
    const { code, out, calls } = await run(
      { [`DELETE /v1/workspaces/${WS_ID}/secrets/${name}`]: () => jsonResponse(204, {}) },
      args,
    );
    expect(code).toBe(0);
    check(out, calls);
  });

  test("returns non-zero when API returns 404 for delete (no route registered)", async () => {
    const { code } = await run({}, ["secrets", "delete", "no-such"]);
    expect(code).not.toBe(0);
  });
});

// ---------------------------------------------------------------------------
// secret list — --json mode, empty-vault hint, human row rendering
// ---------------------------------------------------------------------------

describe("secret list extra branches", () => {
  test.each([
    {
      label: "preserves server metadata when --json is passed",
      args: ["secrets", "list", "--json"],
      secrets: [
        { name: "github", created_at: "2023-11-14T22:13:20Z" },
        { name: "slack", created_at: "2023-11-14T22:13:20.001Z" },
      ],
      check: (out: string) => {
        const parsed = JSON.parse(out) as { secrets: Array<{ name: string }> };
        expect(parsed.secrets).toHaveLength(2);
        expect(parsed.secrets[0]?.name).toBe("github");
      },
    },
    {
      label: "prints empty-vault hint when no secrets exist (human mode)",
      args: ["secrets", "list"],
      secrets: [],
      check: (out: string) => {
        expect(out).toMatch(/no secrets/i);
      },
    },
    {
      label: "prints each secret row name when list is non-empty (human mode)",
      args: ["secrets", "list"],
      secrets: [
        { name: "alpha", created_at: "2023-11-14T22:13:20Z" },
        { name: "beta", created_at: null },
      ],
      check: (out: string) => {
        expect(out).toContain("alpha");
        expect(out).toContain("beta");
      },
    },
  ])("$label", async ({ args, secrets, check }) => {
    const { code, out } = await run(
      { [`GET /v1/workspaces/${WS_ID}/secrets`]: () => jsonResponse(200, { secrets }) },
      args,
    );
    expect(code).toBe(0);
    check(out);
  });
});

// ---------------------------------------------------------------------------
// secret create — --host and --replace
// ---------------------------------------------------------------------------

describe("secret create --host and --replace", () => {
  test("stores the host given with --host and shows HOST in secrets list", async () => {
    await authedScope(async () => {
      let postBody = "";
      const routes: MockRoutes = {
        [`POST /v1/workspaces/${WS_ID}/secrets`]: async (_req, _url, body) => {
          postBody = body ?? "";
          return jsonResponse(201, { name: "grafana" });
        },
        [`GET /v1/workspaces/${WS_ID}/secrets`]: () =>
          jsonResponse(200, {
            secrets: [{ name: "grafana", kind: "custom_secret", host: "randy.grafana.net", shape: "token", created_at: "2026-12-18T00:00:00Z" }],
          }),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["secrets", "create", "grafana", "--host", "randy.grafana.net", "--replace", "old-grafana", `--data={"token":"glsa_test"}`],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        expect(JSON.parse(postBody)).toEqual({
          name: "grafana",
          kind: "custom_secret",
          data: { token: "glsa_test", host: "randy.grafana.net" },
          replaces: "old-grafana",
        });

        const listOut = bufferStream();
        expect(await runCli(["secrets", "list"], { stdout: listOut.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) })).toBe(0);
        expect(listOut.read()).toContain("HOST");
        expect(listOut.read()).toContain("randy.grafana.net");
      });
    });
  });
});
