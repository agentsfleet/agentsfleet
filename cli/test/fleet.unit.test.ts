// Direct Effect-layer test for the requireFleetId guard in fleet.ts —
// covers the `!fleetId` branch (missing id) that is unreachable via the
// normal CLI path because the tree enforces <fleet_id> as a required
// positional before the mutation handlers run. The workspace guard runs
// first, so its stub must succeed for execution to reach the id guard.

import { describe, test, expect } from "bun:test";
import { Effect, Layer } from "effect";

import { archiveEffectFromId, deleteEffectFromId } from "../src/commands/fleet/fleet.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { ValidationError } from "../src/errors/index.ts";
import {
  failureOf,
  newCapture,
  runWith,
  workspacesLayer,
} from "./helpers-memory-layers.ts";

const WS_ID = "01900000-0000-7000-8000-0000000000ws";

const unusedHttp = Layer.succeed(HttpClient, {
  request: () => Effect.die("should not be called — guard fails first"),
});

describe("fleet mutation guards — requireFleetId", () => {
  test.each([
    { label: "deleteEffectFromId when id is undefined", effect: () => deleteEffectFromId(undefined) },
    { label: "deleteEffectFromId when id is empty string", effect: () => deleteEffectFromId("") },
    { label: "archiveEffectFromId when id is undefined", effect: () => archiveEffectFromId(undefined) },
  ])("$label fails with ValidationError", async ({ effect }) => {
    const exit = await runWith(effect(), {
      http: unusedHttp,
      workspaces: workspacesLayer(WS_ID),
      cap: newCapture(),
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/fleet_id is required/i);
    }
  });
});
