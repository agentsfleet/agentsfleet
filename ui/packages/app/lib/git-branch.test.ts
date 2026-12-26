import { describe, expect, it } from "vitest";
import { isSameRepository, splitRepository, validateBranchName } from "./git-branch";

describe("git-branch helpers", () => {
  it("accepts valid Git branch names", () => {
    for (const valid of ["main", "release/v1.2", "feat_123-abc", "  develop  ", "a".repeat(255), `${"a".repeat(200)}/${"b".repeat(200)}`]) {
      expect(validateBranchName(valid)).toBeNull();
    }
  });

  it("rejects empty, overlong, and malformed Git branch names", () => {
    for (const invalid of [
      "",
      "   ",
      "a".repeat(256),
      "é".repeat(128),
      Array.from({ length: 21 }, () => "a".repeat(200)).join("/"),
      "HEAD",
      "@",
      "-leading-dash",
      "trailing.",
      "a..b",
      "ref@{1}",
      "has space",
      "bad\u00a0space",
      "bad\u0085ctrl",
      "bad~name",
      "bad^name",
      "bad:name",
      "bad?name",
      "bad*name",
      "bad[name",
      "bad\\name",
      "leading/slash/",
      "/leading",
      "double//slash",
      "hidden/.dot",
      "branch.lock",
      "branch.LOCK",
    ]) {
      expect(validateBranchName(invalid), invalid).toBe("Enter a Git branch name such as main or feature/login.");
    }
  });

  it("splits owner/name paths and rejects malformed shapes", () => {
    expect(splitRepository("agentsfleet/app")).toEqual({ owner: "agentsfleet", name: "app" });
    expect(splitRepository("only-one")).toBeNull();
    expect(splitRepository("a/b/c")).toBeNull();
    expect(splitRepository("/name")).toBeNull();
    expect(splitRepository("owner/")).toBeNull();
  });

  it("compares GitHub repositories case-insensitively", () => {
    expect(isSameRepository("AgentsFleet/App", "agentsfleet/app")).toBe(true);
    expect(isSameRepository("agentsfleet/app", "agentsfleet/other")).toBe(false);
  });
});
