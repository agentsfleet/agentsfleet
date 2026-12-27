// @vitest-environment node
/**
 * The prime set's loader. A journey takes its fleet's name, messages and the
 * lines it proves from `tests/fixtures/fleets/`, so the loader refusing a
 * file it cannot stand behind is what keeps a journey from running on words
 * nobody wrote.
 */
import { existsSync, readdirSync } from "node:fs";
import * as path from "node:path";
import { describe, expect, it } from "vitest";
import { entry, PRIME_FLEET, primeFleet, proofs, wake } from "./e2e/acceptance/fixtures/prime-fleets";

const FIXTURE_DIR = path.resolve(process.cwd(), "../../../tests/fixtures/fleets");
const ACCEPTANCE_DIR = path.resolve(process.cwd(), "tests/e2e/acceptance");

describe("the prime set", () => {
  it("loads all four composite fleet files on disk, each under its own name", () => {
    const onDisk = readdirSync(FIXTURE_DIR).filter((file) => file.endsWith(".json")).map((file) => file.slice(0, -".json".length)).toSorted();
    expect(onDisk).toHaveLength(4);
    expect(Object.values(PRIME_FLEET).toSorted()).toEqual(onDisk);
    for (const name of Object.values(PRIME_FLEET)) {
      const fixture = primeFleet(name);
      expect(fixture.name).toBe(name);
      expect(fixture.first_message.length).toBeGreaterThan(0);
      expect(fixture.proves.length).toBeGreaterThan(0);
    }
  });

  it("keeps task setup outside the objectives the task's verifier reads", () => {
    const scout = primeFleet(PRIME_FLEET.releaseScout);
    for (const [index, expectedObjective] of [
      [3, /memory_store .*count-to-three.* After it succeeds, call memory_recall .*verify/iu],
      [4, /agentsfleet\/linkwarden.*Slack channel/iu],
    ] as const) {
      const request = entry(scout, scout.follow_ups, index, "task follow-up");
      const paragraphs = request.split("\n\n");
      expect(paragraphs).toHaveLength(2);
      const handoff = entry(scout, paragraphs, 0, "task handoff");
      const objective = entry(scout, paragraphs, 1, "task objective");
      expect(handoff).toContain("task_start");
      expect(handoff).toContain("api_only");
      expect(handoff).not.toMatch(/source_start/u);
      expect(objective).toMatch(expectedObjective);
      expect(objective).not.toMatch(/task_start|api_only|completion (check|statement)|start a task/iu);
    }
  });

  it("has one journey spec per fleet, named for it", () => {
    const specs = readdirSync(path.join(ACCEPTANCE_DIR, "journeys")).filter((file) => file.endsWith(".spec.ts")).toSorted();
    const expected = Object.values(PRIME_FLEET).map((name) => `${name}.spec.ts`).toSorted();
    expect(specs).toEqual(expected);
  });

  it("reads the words a journey sends from the file", () => {
    const research = primeFleet(PRIME_FLEET.researchChat);
    expect(entry(research, research.follow_ups, 0, "follow-up")).toBe("Say hello to the team.");
    expect(research.file_cases).toHaveLength(6);
    for (const item of research.file_cases ?? []) {
      if ("file" in item) expect(existsSync(path.join(FIXTURE_DIR, "files", item.file))).toBe(true);
    }
    const scout = primeFleet(PRIME_FLEET.releaseScout);
    expect(wake(scout, "schedule")).toEqual({kind: "schedule", cron: "* * * * *"});
    expect(wake(scout, "webhook")).toEqual({kind: "webhook", source: "owl-post", secret_name: "owl-post-key"});
    expect(scout.asks_for.map((row) => row.name)).toEqual(["github", "slack"]);
  });

  it("refuses a journey that asserts a different number of lines than the file proves", () => {
    const research = primeFleet(PRIME_FLEET.researchChat);
    expect(proofs(research, 5)(0)).toBe(
      "One message creates Scout via the browser, streams her first reply without reloading, and answers a follow-up in the same chat.",
    );
    expect(() => proofs(research, 3)).toThrow("scout proves 5 lines and its journey asserts 3");
  });

  it("names the list and the place a journey asked for and the file lacks", () => {
    const research = primeFleet(PRIME_FLEET.researchChat);
    expect(() => entry(research, research.follow_ups, 99, "follow-up")).toThrow("scout has no follow-up at 99");
    expect(() => proofs(research, 5)(5)).toThrow("scout has no proof at 5");
    expect(() => wake(research, "webhook")).toThrow("scout wakes on no webhook");
  });
});
