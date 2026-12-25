import { fireEvent, screen, within } from "@testing-library/react";
import { readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import offeredTools from "../../../../rustd/crates/runner/afr_agent/tests/golden/offered_tools.json";
import { additionalToolCases, catalogToolCases, configuredToolCases, preferenceCases, privateToolNames } from "../../../../tests/fixtures/fleet-tool-cases";
import { embedVerificationFixtures } from "../../../../tests/fixtures/fleets/prototype-data";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import { readToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { ev, mockStream, renderThread } from "./fleet-thread/harness";
import { call, running } from "./fleet-tool-calls.fixtures";

const visible = [...catalogToolCases, ...additionalToolCases, ...configuredToolCases];

it("keeps the standalone prototype synchronized with the checked-in verification fixtures", async () => {
  const prototype = resolve(dirname(fileURLToPath(import.meta.url)), "../../../../docs/human_app.html");
  await expect(embedVerificationFixtures(await readFile(prototype, "utf8"))).toMatchFileSnapshot(prototype);
  expect(preferenceCases.map(item => item.name).sort()).toEqual([...privateToolNames].sort());
});

it("covers the runner offer and chat registry with a visible receipt or a privacy assertion for every name", () => {
  // The runner checks its actual tool offer against this golden in afr_agent.
  const inventory = new Set<string>([...offeredTools.map(tool => tool.name), ...Object.values(TOOL_NAME)]);
  // The tool catalog and the MCP discovery conversation supply workspace-dependent offers.
  inventory.add("mcp__docs__lookup");
  for (const tool of configuredToolCases) inventory.add(tool.name);
  const covered = [...visible.map(tool => tool.name), ...privateToolNames];
  expect(covered.sort()).toEqual([...inventory].sort());
});

it.each(visible)("renders five distinct outcomes for $name in the Fleet transcript", tool => {
  const input = {name: tool.name, args: readToolArgs(tool.arguments)};
  const turn = ev({id: "tool-outcomes", role: "user", actor: "steer:operator", status: "received",
    text: "Compare the activity receipts.", tools: [
      call({...input, callId: "success", exitCode: 0}),
      call({...input, callId: "failure", status: "failed"}),
      call({...input, callId: "interrupt", status: "interrupted"}),
      call({...input, callId: "unknown", status: undefined}),
      running({...input, callId: "active"}),
    ]});
  mockStream([turn]);
  const {container} = renderThread();
  fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/}));
  const rows = [...container.querySelectorAll<HTMLElement>("li[data-tool]")];
  expect(rows.map(row => row.dataset.tool)).toEqual(Array(5).fill(tool.name));
  expect(rows.map(row => row.dataset.state)).toEqual(["succeeded", "failed", "interrupted", "settled", "running"]);
  for (const [index, status] of ["Success", "Failed", "Interrupted", "Outcome unavailable", "Running"].entries()) {
    expect(within(rows[index]!).getByRole("button", {name: new RegExp(status + "$")})).toBeTruthy();
  }
  const extra = additionalToolCases.find(item => item.name === tool.name);
  if (extra) expect(within(rows[0]!).getByRole("button").textContent).toContain(extra.label);
});

it("settles every visible tool in one processed turn while retaining every attempted operation", () => {
  const tools = visible.map(tool => call({name: tool.name, args: readToolArgs(tool.arguments), status: "failed",
    callId: tool.name, outputHead: "Invalid parameter"}));
  mockStream([ev({id: "processed-all", role: "user", actor: "steer:operator", status: "processed",
    text: "Review the results.", reply: "Finished.", wallMs: 8000, tools})]);
  const {container} = renderThread();
  fireEvent.click(screen.getByRole("button", {name: "Tool activity: Worked for 8s · " + tools.length + " steps"}));
  const rows = [...container.querySelectorAll<HTMLElement>('li[data-state="recovered"]')];
  expect(rows.map(row => row.dataset.tool)).toEqual(visible.map(tool => tool.name));
  for (const row of rows) {
    const heading = row.querySelector<HTMLElement>("[data-command-heading]");
    const trigger = heading?.closest("button");
    if (!trigger) throw new Error("Missing tool receipt");
    expect(heading?.textContent).toContain("Recovered");
    expect(heading?.textContent).not.toContain("Invalid parameter");
    fireEvent.click(trigger);
    expect(row.textContent).toContain("Invalid parameter");
    expect(row.textContent).not.toContain("Failed:");
    expect(row.querySelector(".text-fleet-failure")).toBeNull();
  }
});
