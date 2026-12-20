// Line-coverage backfill for src/commands/grant/grant.ts. The two exported
// Effect builders (grantListEffectFromArgs / grantDeleteEffectFromArgs)
// are otherwise reached only through cli.ts in grant.integration.test.ts,
// whose happy-path table-render run never enters three inner branches:
//   - the requireValidId failure arm (an invalid uuid on `grant delete`),
//   - the `grant list` jsonMode print-and-return arm,
//   - the `grant list` empty-result info-and-return arm.
// These tests invoke each builder directly with in-memory layers and
// assert the observable effect (typed failure / captured print payload).

import { describe, expect, test } from "bun:test";
import { Exit } from "effect";
import {
  grantDeleteEffectFromArgs,
  grantListEffectFromArgs,
} from "../src/commands/grant/grant.ts";
import {
  httpLayerReturning,
  newCapture,
  runWith,
  workspacesLayer,
} from "./helpers-memory-layers.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const FLEET_ID = "01900000-0000-7000-8000-0000007670f7";
const NO_GRANTS_LINE = "no access grants found";

const runGrant = (
  effect: ReturnType<typeof grantListEffectFromArgs> | ReturnType<typeof grantDeleteEffectFromArgs>,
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

describe("grantListEffectFromArgs json + empty branches", () => {
  test("jsonMode prints the raw response and skips the table render", async () => {
    const body = {
      items: [{ id: "g1", kind: "integration", name: "github", status: "approved" }],
    };
    const { exit, cap } = await runGrant(grantListEffectFromArgs(undefined, FLEET_ID), body, true);
    expect(Exit.isSuccess(exit)).toBe(true);
    // jsonMode arm fired: printJson saw the whole response, info untouched.
    expect(cap.jsons).toHaveLength(1);
    expect(cap.jsons[0]).toEqual(body);
    expect(cap.infos).toHaveLength(0);
  });

  test("empty grant list (no jsonMode) emits the no-grants info line", async () => {
    const { exit, cap } = await runGrant(grantListEffectFromArgs(FLEET_ID, undefined), { items: [] });
    expect(Exit.isSuccess(exit)).toBe(true);
    // empty arm fired: info carries the no-grants line, no table, no json.
    expect(cap.infos).toEqual([NO_GRANTS_LINE]);
    expect(cap.jsons).toHaveLength(0);
  });

  test("missing items field is treated as an empty list", async () => {
    const { exit, cap } = await runGrant(grantListEffectFromArgs(FLEET_ID, undefined), {});
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos).toEqual([NO_GRANTS_LINE]);
  });
});

describe("grantDeleteEffectFromArgs id validation branch", () => {
  test("a malformed fleet id fails with ValidationError carrying the uuidv7 hint", async () => {
    const { exit } = await runGrant(grantDeleteEffectFromArgs("not-a-uuid", FLEET_ID));
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      // The failure is the typed ValidationError minted by requireValidId.
      const text = String(exit.cause);
      expect(text).toContain("ValidationError");
      expect(text).toContain("invalid fleet_id");
      expect(text).toContain("pass a valid uuidv7");
    }
  });

  test("a valid fleet id but malformed grant id also fails validation", async () => {
    const { exit } = await runGrant(grantDeleteEffectFromArgs(FLEET_ID, "bad-grant"));
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const text = String(exit.cause);
      expect(text).toContain("ValidationError");
      // The field is `id`, not `grant_id`: §2 gave grants one identity column
      // named `id` with no alias, and `GRANT_ID_FIELD` follows the column.
      expect(text).toContain("invalid id");
      expect(text).toContain("pass a valid uuidv7");
    }
  });
});

describe("grantDeleteEffectFromArgs JSON mode", () => {
  test("prints a deleted payload and skips the human success line", async () => {
    const { exit, cap } = await runGrant(grantDeleteEffectFromArgs(FLEET_ID, FLEET_ID), {}, true);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.jsons).toEqual([{ deleted: true, id: FLEET_ID }]);
    expect(cap.infos).toEqual([]);
  });

  test("revoke prints from the fleet's next run", async () => {
    const { exit, cap } = await runGrant(grantDeleteEffectFromArgs(FLEET_ID, FLEET_ID), {}, false);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.successes[0]).toContain("from the fleet's next run");
    expect(cap.successes[0]).toContain("a run in progress keeps what it was issued");
  });
});
