import { test, expect } from "bun:test";

import {
  wsFleetsPath,
  wsFleetPath,
  wsFleetMessagesPath,
  wsFleetTurnsPath,
  wsFleetTurnsStreamPath,
  wsSecretsPath,
  wsSecretPath,
  wsGrantsListPath,
  wsGrantPath,
} from "../src/lib/api-paths.ts";

// ── api-paths.ts (URL-encoding guard) ───────────────────────────────────

test("path helpers URL-encode workspace id and fleet id components", () => {
  const ws = "ws/with slash";
  const z = "agt spaces";
  expect(wsFleetsPath(ws)).toBe("/v1/workspaces/ws%2Fwith%20slash/fleets");
  expect(wsFleetPath(ws, z)).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/fleets/agt%20spaces",
  );
  expect(wsFleetMessagesPath(ws, z)).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/fleets/agt%20spaces/messages",
  );
  expect(wsFleetTurnsPath(ws, z)).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/fleets/agt%20spaces/turns",
  );
  expect(wsFleetTurnsStreamPath(ws, z)).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/fleets/agt%20spaces/turns/stream",
  );
  expect(wsSecretsPath(ws)).toBe("/v1/workspaces/ws%2Fwith%20slash/secrets");
  expect(wsSecretPath(ws, "github_token")).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/secrets/github_token",
  );
  expect(wsGrantsListPath(ws, z)).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/fleets/agt%20spaces/integration-grants",
  );
  expect(wsGrantPath(ws, z, "grant_x")).toBe(
    "/v1/workspaces/ws%2Fwith%20slash/fleets/agt%20spaces/integration-grants/grant_x",
  );
});
