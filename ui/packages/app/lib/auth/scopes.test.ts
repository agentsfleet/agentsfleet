import { describe, expect, it } from "vitest";
import { parseScopeClaim } from "./scopes";

describe("parseScopeClaim", () => {
  it("uses the same downward grants as the daemon", () => {
    expect([...parseScopeClaim("model:admin")].sort()).toEqual(["model:admin", "model:read"]);
    expect([...parseScopeClaim("runner:write")].sort()).toEqual(["runner:read", "runner:write"]);
    expect([...parseScopeClaim("  fleet:admin   fleet:read  ")].sort()).toEqual(["fleet:admin", "fleet:read", "fleet:write"]);
  });

  it("does not grant write, register or admin from a read scope", () => {
    const read = parseScopeClaim("model:read runner:read fleet:read");
    expect(read.has("model:admin")).toBe(false);
    expect(read.has("runner:write")).toBe(false);
    expect(read.has("runner:register")).toBe(false);
    expect(read.has("fleet:write")).toBe(false);
  });

  it.each(["constructor", "toString", "hasOwnProperty", "__proto__", "unknown:scope"])(
    "leaves %s without implied permissions", scope => {
      expect([...parseScopeClaim(scope)]).toEqual([scope]);
    },
  );

  it("grants no permissions for unavailable, non-string or blank claims", () => {
    for (const value of [undefined, null, ["fleet:admin"], { platform_admin: true }, " "]) {
      expect(parseScopeClaim(value).size).toBe(0);
    }
  });
});
