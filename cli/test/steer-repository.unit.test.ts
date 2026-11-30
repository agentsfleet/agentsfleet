import { expect, test } from "bun:test";
import { Effect, Layer } from "effect";
import { renderRepository } from "../src/commands/fleet/tasks.ts";
import { Output } from "../src/services/output.ts";
import type { DurableTaskDetail } from "../src/commands/fleet/task-read.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { durableTaskDetail, HEAD, COMMIT, TASK, INSTANT } from "./helpers-steered-work.ts";
async function render(task: DurableTaskDetail): Promise<string[]> {
  const lines: string[] = [];
  await Effect.runPromise(renderRepository(task).pipe(Effect.provide(Layer.succeed(Output,
    {...outputDouble(), info: (line: string) => Effect.sync(() => {lines.push(line);})}))));
  return lines;
}

test("saved publications distinguish confirmed heads from unknown effects and local edits", async () => {
  const detail = durableTaskDetail();
  const receipt = {effect_id: TASK, ordinal: 1, state: "unknown" as const, expected_head: HEAD,
    tested_tree: HEAD, commit: COMMIT, pull_request_url: "https://github.com/agentsfleet/agentsfleet/pull/803"};
  const unknown = await render({...detail, publication: receipt});
  expect(unknown.join("\n")).toContain("Local edits and saved recovery files are not a confirmed publication.");
  expect(unknown.join("\n")).toContain("Publication unknown: no confirmed published head");
  expect(unknown.join("\n")).not.toContain(COMMIT);
  expect(unknown.at(-1)).toBe("No saved check dependency is recorded.");
  expect((await render({...detail, publication: {...receipt, state: "confirmed"}})).join("\n")).toContain(`Published head: ${COMMIT}`);
  expect((await render({...detail, publication: {...receipt, state: "confirmed", commit: null}})).join("\n")).toContain("Publication confirmed: no confirmed published head");
});

test("check results carry saved-head provenance, each check's app, and terminal-safe labels", async () => {
  const detail = durableTaskDetail();
  const dependency = {active: true, head: HEAD, updated_at: INSTANT, checks: [
    {id: 1, name: "test", app: "github-actions", status: "completed", conclusion: "success"},
    {id: 2, name: "Vercel – agentsfleet-app", app: "vercel", status: "queued", conclusion: null},
    {id: 3, name: "Greptile Review", app: "", status: "\u001b[31min_progress\u001b[0m", conclusion: null},
  ]};
  const active = (await render({...detail, dependency})).join("\n");
  expect(active).toContain(`Waiting for checks at ${HEAD}`);
  expect(active).toContain("not a fresh remote check");
  expect(active).toContain("test: completed / success · github-actions");
  expect(active).toContain("Vercel – agentsfleet-app: queued / no conclusion · vercel");
  expect(active).toContain("Greptile Review: in_progress / no conclusion");
  expect(active).not.toContain("Greptile Review: in_progress / no conclusion ·");
  expect(active).not.toContain("\u001b");
  expect((await render({...detail, dependency: {...dependency, active: false}})).join("\n")).toContain(`Saved check results at ${HEAD}`);
});

test("API-only and older tasks produce no invented repository progress", async () => {
  const detail = durableTaskDetail();
  expect(await render({...detail, context: {...detail.context, target: {kind: "api_only"}}})).toEqual([]);
  const {target: _target, ...context} = detail.context;
  expect(await render({...detail, context})).toEqual([]);
});
