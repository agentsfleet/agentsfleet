// Direct Effect-layer tests for turnsEffectFromFlags — covers the
// ValidationError guard (missing fleetId) that is unreachable via the
// normal CLI path because the tree enforces <fleet_id> as a required
// positional before the handler runs.

import { describe, test, expect } from "bun:test";
import { Effect, Layer } from "effect";

import { turnsEffectFromFlags } from "../src/commands/fleet/turns.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { ValidationError } from "../src/errors/index.ts";
import { failureOf, newCapture, runWith } from "./helpers-memory-layers.ts";

const unusedHttp = Layer.succeed(HttpClient, {
  request: () => Effect.die("should not be called"),
});

const unusedWorkspaces = Layer.succeed(Workspaces, {
  load: Effect.die("should not be called"),
  save: () => Effect.die("should not be called"),
});

describe("turnsEffectFromFlags — ValidationError guard", () => {
  test.each([
    { label: "undefined", fleetId: undefined },
    { label: "empty string", fleetId: "" },
  ])("fails with ValidationError when fleetId is $label", async ({ fleetId }) => {
    const exit = await runWith(turnsEffectFromFlags({ fleetId }), {
      http: unusedHttp,
      workspaces: unusedWorkspaces,
      cap: newCapture(),
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/fleet_id is required/i);
      expect(err.suggestion).toMatch(/agentsfleet fleet turns/);
    }
  });
});
