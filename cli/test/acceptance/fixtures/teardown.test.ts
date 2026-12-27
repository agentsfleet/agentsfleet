import { expect, spyOn, test } from "bun:test";
import { saveWorkspaces } from "@src/lib/state";
import { withFreshStateDir } from "@tests/helpers-cli-state";
import * as cli from "./cli.js";
import { cleanWorkspaceFleets } from "./teardown.ts";

const workspaceId = "0195b4ba-8d3a-7f13-8abc-000000000010";
const fleetId = "0195b4ba-8d3a-7f13-8abc-000000000011";
const options = { workspaceId, runPrefix: "probe" };
const response = (body: unknown) => ({ stdout: JSON.stringify(body), code: 0, durationMs: 0, stderr: "" });

async function withWorkspace(body: (env: Record<string, string>) => Promise<void>) {
  await withFreshStateDir(async (dir) => {
    const env = { AGENTSFLEET_STATE_DIR: dir };
    await saveWorkspaces(env, { current_workspace_id: workspaceId, items: [] });
    await body(env);
  });
}

test("teardown scopes every page and removes only this run's fleets, including later pages", async () => {
  await withWorkspace(async (env) => {
    const run = spyOn(cli, "runFleetctl")
      .mockResolvedValueOnce(response({ items: [{ id: "0195b4ba-8d3a-7f13-8abc-000000000012", name: "probe2-fleet" }], next_cursor: "next" }))
      .mockResolvedValueOnce(response({ items: [{ id: fleetId, name: "probe-fleet" }], next_cursor: null }))
      .mockResolvedValue(response({ deleted: true }));
    try {
      expect(await cleanWorkspaceFleets(env, options)).toBe(1);
      expect(run.mock.calls.map(([args]) => args)).toEqual([
        ["fleet", "list", "--workspace", workspaceId, "--json"],
        ["fleet", "list", "--workspace", workspaceId, "--starting-after", "next", "--json"],
        ["fleet", "delete", fleetId, "--json"],
      ]);
    } finally { run.mockRestore(); }
  });
});

test("teardown refuses a mismatched workspace before listing or deleting", async () => {
  await withWorkspace(async (env) => {
    const run = spyOn(cli, "runFleetctl").mockResolvedValue(response({ items: [], next_cursor: null }));
    try {
      await expect(cleanWorkspaceFleets(env, { ...options, workspaceId: "different" })).rejects.toThrow("workspace");
      expect(run).not.toHaveBeenCalled();
    } finally { run.mockRestore(); }
  });
});

test("teardown refuses a cursor cycle before any deletes", async () => {
  await withWorkspace(async (env) => {
    const run = spyOn(cli, "runFleetctl").mockResolvedValue(response({
      items: [{ id: fleetId, name: "probe-fleet" }], next_cursor: "again",
    }));
    try {
      await expect(cleanWorkspaceFleets(env, options)).rejects.toThrow("repeated");
      expect(run.mock.calls.map(([args]) => args[1])).toEqual(["list", "list"]);
    } finally { run.mockRestore(); }
  });
});
