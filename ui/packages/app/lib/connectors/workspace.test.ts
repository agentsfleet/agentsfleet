import { expect, it } from "vitest";
import { z } from "zod";
import { workspaceScope } from "./workspace";

const workspace = "0199a801-1000-7000-8000-0000000000af";

it("accepts the same UUID versions and variants as the workspace API", () => {
  const expected = z.uuidv7();
  for (const version of "0123456789abcdef") {
    for (const variant of "0123456789abcdef") {
      const id = workspace.replace("-7000-8000", `-${version}000-${variant}000`);
      expect(workspaceScope(id).ok).toBe(expected.safeParse(id).success);
    }
  }
});

it("binds the normalized workspace to exactly one parameter", () => {
  const id = workspace.toUpperCase();
  expect(workspaceScope("  " + id + " ")).toEqual({ok: true, data: id, query: "?workspace_id=" + id});
  for (const value of [workspace + "&workspace_id=" + workspace, [workspace], {}, "", false, 0]) {
    expect(workspaceScope(value)).toMatchObject({ok: false, status: 400});
  }
  for (const value of [undefined, null]) expect(workspaceScope(value)).toEqual({ok: true, data: undefined, query: ""});
});
