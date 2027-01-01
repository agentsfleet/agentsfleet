import { fireEvent, screen, within } from "@testing-library/react";
import { readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import offeredTools from "../../../../rustd/crates/runner/afr_agent/tests/golden/offered_tools.json";
import { additionalToolCases, catalogToolCases, configuredToolCases, preferenceCases, privateToolNames } from "../../../../tests/fixtures/fleet-tool-cases";
import { embedVerificationFixtures } from "../../../../tests/fixtures/fleets/prototype-data";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import { readToolArgs, type ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { ev, mockStream, renderThread } from "./fleet-thread/harness";
import { call, renderCalls, running } from "./fleet-tool-calls.fixtures";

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

it("renders five distinct outcomes for every visible tool in the Fleet transcript", () => {
  type ToolInput = {name: string; args: ReturnType<typeof readToolArgs>};
  const specs = [
    {id: "t-succeeded", state: "succeeded", status: "Success", make: (input: ToolInput, callId: string) => call({...input, callId, exitCode: 0})},
    {id: "t-failed", state: "failed", status: "Failed", make: (input: ToolInput, callId: string) => call({...input, callId, status: "failed"})},
    {id: "t-interrupted", state: "interrupted", status: "Interrupted", make: (input: ToolInput, callId: string) => call({...input, callId, status: "interrupted"})},
    {id: "t-settled", state: "settled", status: "Outcome unavailable", make: (input: ToolInput, callId: string) => call({...input, callId, status: undefined})},
    {id: "t-running", state: "running", status: "Running", make: (input: ToolInput, callId: string) => running({...input, callId})},
  ] as const;
  mockStream(specs.map(spec => ev({
    id: spec.id,
    role: "user",
    actor: "steer:operator",
    status: "received",
    text: `Compare ${spec.state} receipts.`,
    tools: visible.map(tool => spec.make({name: tool.name, args: readToolArgs(tool.arguments)}, `${tool.name}:${spec.state}`)),
  })));
  const {container} = renderThread();
  for (const toggle of screen.getAllByRole("button", {name: /^Tool activity:/})) {
    fireEvent.click(toggle);
  }
  const rows = [...container.querySelectorAll<HTMLElement>("li[data-tool]")];
  expect(rows).toHaveLength(visible.length * specs.length);
  for (const [specIndex, spec] of specs.entries()) {
    const slice = rows.slice(specIndex * visible.length, (specIndex + 1) * visible.length);
    expect(slice.map(row => row.dataset.tool)).toEqual(visible.map(tool => tool.name));
    expect(slice.map(row => row.dataset.state)).toEqual(Array(visible.length).fill(spec.state));
    for (const [toolIndex, tool] of visible.entries()) {
      const row = slice[toolIndex];
      if (!row) throw new Error(`Missing row for ${tool.name} (${spec.state})`);
      expect(within(row).getByRole("button", {name: new RegExp(spec.status + "$")})).toBeTruthy();
      if (spec.state === "succeeded") {
        const extra = additionalToolCases.find(item => item.name === tool.name);
        if (extra) expect(within(row).getByRole("button").textContent).toContain(extra.label);
      }
    }
  }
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

it("offers a full read for omitted required inputs, excluding optional, private and redacted calls", () => {
  const calls: {name: string; args?: ToolArgs}[] = [
    ...offeredTools.map(({name}) => ({name})),
    {name: "propose_change"},
    {name: "custom_tool"},
    {name: "browser_open", args: {url: null}},
    {name: "notify", args: {message: "«secret:DEPLOY»"}},
    {name: "file_read", args: {path: "release.md"}},
  ];
  renderCalls(calls.map((tool, i) => call({...tool, callId: `call-${i}`, outputHead: "Done", outputLineCount: 1})));
  // A schedule defaults to create, which requires a prompt even though list and cancel do not.
  const required = offeredTools.filter(({name, parameters}) => !privateToolNames.includes(name) && (
    parameters.required?.length || parameters.oneOf?.every(choice => choice.required.length) || name === "schedule"
  ));
  const toggles = screen.getAllByRole("button", {name: "Show all"});
  // The publishing task alone adds propose_change, which requires a validation command.
  const expandableTools = toggles.map(toggle => toggle.closest("li[data-tool]")?.getAttribute("data-tool"));
  expect(expandableTools).toEqual([...required.map(tool => tool.name), "propose_change"]);
});
