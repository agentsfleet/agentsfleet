// Deployment binding, end to end through runCli.
//
// The credential and the deployment that minted it are one fact, and these
// walk the operator journeys where the two can come apart: logging out and
// back in, switching deployments mid-life, and pointing a command somewhere
// the credential was never issued.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import {
  bufferStream,
  withAuthedStateDir,
  cliEnv,
} from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";
import { DEFAULT_API_URL } from "../src/util/url.ts";

const WS_ID = "01900000-0000-7000-8000-0000005e4e71";
const FLEET_ID = "01900000-0000-7000-8000-0000005e4e72";

describe("scenario 5 — a named target wins, and a wrong pair fails at the server", () => {
  test("--api sends the request to the named deployment even though the credential came from another", async () => {
    await withAuthedStateDir(
      { workspaceId: WS_ID, sessionId: "sess_bind", apiUrl: DEFAULT_API_URL },
      async () => {
        const routes: MockRoutes = {
          [`GET /v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns`]: () =>
            jsonResponse(401, {
              title: "Unauthorized",
              error_code: "UZ-AUTH-001",
              detail: "credential not recognised by this deployment",
            }),
        };
        await withMockApi(routes, async (apiUrl, calls) => {
          const out = bufferStream();
          const err = bufferStream();
          const code = await runCli(["fleet", "turns", FLEET_ID, "--api", apiUrl], {
            stdout: out.stream,
            stderr: err.stream,
            env: cliEnv(),
          });

          // The guard does NOT refuse: the operator named the target, so the
          // request goes out and the deployment that never issued the
          // credential is the one that rejects it.
          expect(calls.length).toBeGreaterThan(0);
          expect(code).not.toBe(0);

          // And the operator is told where to look.
          const text = `${out.read()}${err.read()}`;
          expect(text).toContain("agentsfleet login");
          expect(text).toContain("AGENTSFLEET_API_URL");
        });
      },
    );
  });
});
