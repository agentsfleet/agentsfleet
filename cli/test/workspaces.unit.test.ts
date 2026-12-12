// Direct unit tests for src/services/workspaces.ts.
//
// workspacesLayer wraps the on-disk loadWorkspacesRaw / saveWorkspacesRaw
// via Effect.tryPromise; its error path fires when the underlying fs call
// throws (unreadable file).
//
// Every test runs inside withFreshStateDir so disk reads/writes go to a
// temp dir; process.env.AGENTSFLEET_STATE_DIR is restored on exit.

import { describe, test, expect } from "bun:test";
import fs from "node:fs/promises";
import path from "node:path";
import { Cause, Effect, Exit, Option } from "effect";
import { STATE_FILE_WORKSPACES } from "../src/lib/state.ts";
import {
  Workspaces,
  workspacesLayer,
  type WorkspacesValue,
} from "../src/services/workspaces.ts";
import { UnexpectedError } from "../src/errors/index.ts";
import { withFreshStateDir } from "./helpers-cli-state.ts";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const EMPTY_WS: WorkspacesValue = { current_workspace_id: null, items: [] };
const TEST_RECORDED_AT_MS = 1_000_000 as const;

const WS_A: WorkspacesValue = {
  current_workspace_id: "ws-1",
  items: [{ workspace_id: "ws-1", name: "Alpha", created_at: new Date(TEST_RECORDED_AT_MS).toISOString() }],
};

const WS_B: WorkspacesValue = {
  current_workspace_id: "ws-2",
  items: [
    { workspace_id: "ws-1", name: "Alpha", created_at: new Date(TEST_RECORDED_AT_MS).toISOString() },
    { workspace_id: "ws-2", name: "Beta", created_at: "1970-01-01T00:33:20Z" },
  ],
};

/** Run an Effect against workspacesLayer and extract the success value. */
async function runLoad(stateDir: string): Promise<WorkspacesValue> {
  void stateDir; // AGENTSFLEET_STATE_DIR already set by withFreshStateDir
  return Effect.runPromise(
    Effect.flatMap(Workspaces, (svc) => svc.load).pipe(
      Effect.provide(workspacesLayer(process.env)),
    ),
  );
}

async function runSave(
  stateDir: string,
  next: WorkspacesValue,
): Promise<void> {
  void stateDir;
  return Effect.runPromise(
    Effect.flatMap(Workspaces, (svc) => svc.save(next)).pipe(
      Effect.provide(workspacesLayer(process.env)),
    ),
  );
}

// ---------------------------------------------------------------------------
// workspacesLayer — disk-backed
// ---------------------------------------------------------------------------

describe("workspacesLayer — load (disk)", () => {
  test("returns empty defaults when workspaces.json does not exist", async () => {
    const result = await withFreshStateDir(async (dir) => runLoad(dir));
    expect(result.current_workspace_id).toBeNull();
    expect(result.items).toHaveLength(0);
  });

  test("round-trip: save then load returns the saved value", async () => {
    const result = await withFreshStateDir(async (dir) => {
      await runSave(dir, WS_A);
      return runLoad(dir);
    });
    expect(result.current_workspace_id).toBe("ws-1");
    expect(result.items).toHaveLength(1);
    expect(result.items[0]?.name).toBe("Alpha");
  });

  test("second save overwrites the first", async () => {
    const result = await withFreshStateDir(async (dir) => {
      await runSave(dir, WS_A);
      await runSave(dir, WS_B);
      return runLoad(dir);
    });
    expect(result.current_workspace_id).toBe("ws-2");
    expect(result.items).toHaveLength(2);
  });

  test("null workspace_id and null-name item persists correctly", async () => {
    const withNullName: WorkspacesValue = {
      current_workspace_id: null,
      items: [{ workspace_id: "ws-null-name", name: null, created_at: null }],
    };
    const result = await withFreshStateDir(async (dir) => {
      await runSave(dir, withNullName);
      return runLoad(dir);
    });
    expect(result.current_workspace_id).toBeNull();
    expect(result.items[0]?.name).toBeNull();
    expect(result.items[0]?.created_at).toBeNull();
  });

  test("malformed JSON shapes in workspaces.json fall back cleanly without crashing", async () => {
    await withFreshStateDir(async (dir) => {
      const target = path.join(dir, STATE_FILE_WORKSPACES);
      await fs.writeFile(target, "null\n");
      expect(await runLoad(dir)).toEqual({
        tenant_id: null,
        current_workspace_id: null,
        items: [],
      });

      await fs.writeFile(target, JSON.stringify({ tenant_id: 42, items: "not-an-array" }));
      expect(await runLoad(dir)).toEqual({
        tenant_id: null,
        current_workspace_id: null,
        items: [],
      });

      await fs.writeFile(
        target,
        JSON.stringify({
          tenant_id: "ten-1",
          current_workspace_id: "ws-good",
          items: [
            null,
            "bad-entry",
            { workspace_id: 99, name: "bad-id" },
            { workspace_id: "ws-good", name: "Good", created_at: "2026-12-12T00:00:00Z" },
          ],
        }),
      );
      expect(await runLoad(dir)).toEqual({
        tenant_id: "ten-1",
        current_workspace_id: "ws-good",
        items: [{ workspace_id: "ws-good", name: "Good", created_at: "2026-12-12T00:00:00Z" }],
      });
    });
  });
});

describe("workspacesLayer — load error path", () => {
  test("non-ENOENT IO error surfaces as UnexpectedError with the cause embedded", async () => {
    // A directory where the state file is expected makes readFile throw
    // EISDIR — a non-ENOENT, non-SyntaxError error that propagates through
    // readJsonRecord to the load catch. Deterministic for every uid, unlike chmod
    // 000 (which the file owner / root can still read).
    const exit = await withFreshStateDir(async (dir) => {
      await fs.mkdir(path.join(dir, "workspaces.json"));
      return Effect.runPromiseExit(
        Effect.flatMap(Workspaces, (svc) => svc.load).pipe(
          Effect.provide(workspacesLayer(process.env)),
        ),
      );
    });

    expect(Exit.isFailure(exit)).toBe(true);
    const err = Exit.isFailure(exit)
      ? Option.getOrNull(Cause.findErrorOption(exit.cause))
      : null;
    expect(err).toBeInstanceOf(UnexpectedError);
    const ue = err as UnexpectedError;
    expect(ue.detail).toMatch(/workspaces load failed/);
    // The catch embeds the underlying Error.message (the EISDIR text).
    expect(ue.detail).toMatch(/EISDIR|illegal operation on a directory/i);
    expect(ue.suggestion).toMatch(/permissions/);
  });
});

describe("workspacesLayer — save error path (lines 30-35)", () => {
  test("UnexpectedError when state dir is a file (save cannot mkdir)", async () => {
    const exit = await withFreshStateDir(async (dir) => {
      // Replace the dir with a plain file so mkdir inside writeJson throws.
      const blocker = path.join(dir, "blocker");
      await fs.writeFile(blocker, "x");
      const prevDir = process.env.AGENTSFLEET_STATE_DIR;
      process.env.AGENTSFLEET_STATE_DIR = blocker;
      try {
        return await Effect.runPromiseExit(
          Effect.flatMap(Workspaces, (svc) => svc.save(EMPTY_WS)).pipe(
            Effect.provide(workspacesLayer(process.env)),
          ),
        );
      } finally {
        if (prevDir === undefined) delete process.env.AGENTSFLEET_STATE_DIR;
        else process.env.AGENTSFLEET_STATE_DIR = prevDir;
      }
    });

    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(UnexpectedError);
      const ue = err as UnexpectedError;
      expect(ue.detail).toMatch(/workspaces save failed/);
      expect(ue.suggestion).toMatch(/permissions/);
    }
  });
});
