import { describe, expect, test } from "bun:test";
import { Exit } from "effect";
import {
  accessAllowEffectFromArgs,
  accessListEffectFromArgs,
  accessRestrictEffectFromArgs,
} from "../src/commands/access/access.ts";
import {
  reposAddEffectFromArgs,
  reposListEffectFromArgs,
  reposRemoveEffectFromArgs,
  reposUpdateEffectFromArgs,
} from "../src/commands/access/repos.ts";
import {
  httpLayerReturning,
  newCapture,
  runWith,
  workspacesLayer,
} from "./helpers-memory-layers.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const FLEET_ID = "01900000-0000-7000-8000-0000007670f7";
const NO_ACCESS_LINE = "no workspace apps, secrets, or MCP servers configured";
const NO_REPOS_LINE = "no checkout repositories configured";

const runEffect = (
  effect:
    | ReturnType<typeof accessListEffectFromArgs>
    | ReturnType<typeof accessRestrictEffectFromArgs>
    | ReturnType<typeof accessAllowEffectFromArgs>
    | ReturnType<typeof reposListEffectFromArgs>
    | ReturnType<typeof reposAddEffectFromArgs>
    | ReturnType<typeof reposUpdateEffectFromArgs>
    | ReturnType<typeof reposRemoveEffectFromArgs>,
  payload: unknown = {},
  jsonMode = false,
) => {
  const cap = newCapture();
  return runWith(effect, {
    jsonMode,
    http: httpLayerReturning(payload),
    cap,
    workspaces: workspacesLayer(WS_ID),
  }).then((exit) => ({ exit, cap }));
};

describe("accessListEffectFromArgs json + empty branches", () => {
  test("jsonMode prints the raw response and skips the table render", async () => {
    const body = {
      items: [{ restriction_id: null, namespace: "vault", resource_type: "app", name: "github", status: "allowed" }],
    };
    const { exit, cap } = await runEffect(accessListEffectFromArgs(undefined, FLEET_ID), body, true);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.jsons).toHaveLength(1);
    expect(cap.jsons[0]).toEqual(body);
    expect(cap.infos).toHaveLength(0);
  });

  test("empty access list emits the no-access info line", async () => {
    const { exit, cap } = await runEffect(accessListEffectFromArgs(FLEET_ID, undefined), { items: [] });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos).toEqual([NO_ACCESS_LINE]);
    expect(cap.jsons).toHaveLength(0);
  });

  test("missing items field is treated as empty", async () => {
    const { exit, cap } = await runEffect(accessListEffectFromArgs(FLEET_ID, undefined), {});
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos).toEqual([NO_ACCESS_LINE]);
  });
});

describe("accessRestrictEffectFromArgs & accessAllowEffectFromArgs validation + JSON branches", () => {
  test("malformed fleet id fails validation", async () => {
    const { exit } = await runEffect(accessAllowEffectFromArgs("not-a-uuid", FLEET_ID));
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const text = String(exit.cause);
      expect(text).toContain("ValidationError");
      expect(text).toContain("invalid fleet_id");
    }
  });

  test("malformed restriction id fails validation", async () => {
    const { exit } = await runEffect(accessAllowEffectFromArgs(FLEET_ID, "bad-id"));
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const text = String(exit.cause);
      expect(text).toContain("ValidationError");
      expect(text).toContain("invalid id");
    }
  });

  test("restrict prints JSON response in jsonMode", async () => {
    const created = { id: FLEET_ID, namespace: "mcp", name: "notion" };
    const { exit, cap } = await runEffect(
      accessRestrictEffectFromArgs(FLEET_ID, "notion", "mcp"),
      created,
      true,
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.jsons).toEqual([created]);
  });

  test("allow prints deleted payload in jsonMode and restoration note in text mode", async () => {
    const jsonRes = await runEffect(accessAllowEffectFromArgs(FLEET_ID, FLEET_ID), {}, true);
    expect(Exit.isSuccess(jsonRes.exit)).toBe(true);
    expect(jsonRes.cap.jsons).toEqual([{ deleted: true, id: FLEET_ID }]);

    const textRes = await runEffect(accessAllowEffectFromArgs(FLEET_ID, FLEET_ID), {}, false);
    expect(Exit.isSuccess(textRes.exit)).toBe(true);
    expect(textRes.cap.successes[0]).toContain("from the fleet's next run");
  });
});

describe("repos effects json + empty + validation branches", () => {
  test("empty repos list emits info line and jsonMode prints raw response", async () => {
    const empty = await runEffect(reposListEffectFromArgs(FLEET_ID), { items: [] });
    expect(Exit.isSuccess(empty.exit)).toBe(true);
    expect(empty.cap.infos).toEqual([NO_REPOS_LINE]);

    const body = { items: [{ id: FLEET_ID, provider: "github", repository: "acme/widget" }] };
    const jsonRes = await runEffect(reposListEffectFromArgs(FLEET_ID), body, true);
    expect(Exit.isSuccess(jsonRes.exit)).toBe(true);
    expect(jsonRes.cap.jsons).toEqual([body]);
  });

  test("repos add/remove validate ids and print JSON", async () => {
    const badRemove = await runEffect(reposRemoveEffectFromArgs(FLEET_ID, "bad-repo"));
    expect(Exit.isFailure(badRemove.exit)).toBe(true);

    const added = await runEffect(
      reposAddEffectFromArgs(FLEET_ID, "acme/widget", "github", undefined),
      { id: FLEET_ID, provider: "github", repository: "acme/widget" },
      true,
    );
    expect(Exit.isSuccess(added.exit)).toBe(true);
    expect(added.cap.jsons).toEqual([{ id: FLEET_ID, provider: "github", repository: "acme/widget" }]);

    const removed = await runEffect(reposRemoveEffectFromArgs(FLEET_ID, FLEET_ID), {}, true);
    expect(Exit.isSuccess(removed.exit)).toBe(true);
    expect(removed.cap.jsons).toEqual([{ deleted: true, id: FLEET_ID }]);

    const badBoth = await runEffect(reposUpdateEffectFromArgs(FLEET_ID, FLEET_ID, "main", true));
    expect(Exit.isFailure(badBoth.exit)).toBe(true);
    const badNeither = await runEffect(reposUpdateEffectFromArgs(FLEET_ID, FLEET_ID, undefined, false));
    expect(Exit.isFailure(badNeither.exit)).toBe(true);

    const updated = await runEffect(
      reposUpdateEffectFromArgs(FLEET_ID, FLEET_ID, "release/v2", false),
      { id: FLEET_ID, provider: "github", repository: "acme/widget", base_branch: "release/v2" },
      false,
    );
    expect(Exit.isSuccess(updated.exit)).toBe(true);
    expect(updated.cap.successes[0]).toContain("release/v2");

    const cleared = await runEffect(
      reposUpdateEffectFromArgs(FLEET_ID, FLEET_ID, undefined, true),
      { id: FLEET_ID, provider: "github", repository: "acme/widget", base_branch: null },
      false,
    );
    expect(Exit.isSuccess(cleared.exit)).toBe(true);
    expect(cleared.cap.successes[0]).toContain("repository default");
  });
});
