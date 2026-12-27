import { fireEvent, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { rowToTurn } from "@/lib/streaming/fleet-stream-row";
import { row } from "./helpers/fleet-stream-fixtures";
import { leftRunning } from "./helpers/background-process";
import { mockStream, renderThread } from "./fleet-thread/harness";
import { catalogToolCases, linkwardenToolCases, privateToolNames, savedToolTrace } from "../../../../tests/fixtures/fleet-tool-cases";

const cells = () => [...document.querySelectorAll<HTMLElement>("li[data-tool]")];
const restoreCommand = 'timeout 20 curl -s -o /dev/null -w "%{http_code}\\n" https://registry.npmjs.org/vitest;';
const STRUCTURED_OUTPUT = new Map([
  ["update_plan", "Compare digests"], ["spawn_agent", "Subagent 1 started"],
  ["send_input", "Input accepted"], ["followup_task", "Input accepted"], ["wait_agent", "The digests match.\nUntracked files were included."],
  ["list_agents", "Subagent 1 · Done"], ["interrupt_agent", "Interrupt requested"], ["close_agent", "Close requested"],
]);

function renderTrace(trace: ReturnType<typeof savedToolTrace>) {
  mockStream([rowToTurn(row({tool_calls: trace}))]);
  renderThread();
  fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/}));
}

it("renders saved catalog tool arguments and outcomes in Fleet chat", () => {
  renderTrace(savedToolTrace(catalogToolCases));
  const rendered = cells();
  expect(rendered).toHaveLength(catalogToolCases.length);
  for (const [index, tool] of catalogToolCases.entries()) {
    const cell = rendered[index];
    if (!cell) throw new Error(`Missing tool cell for ${tool.name}`);
    expect(cell.dataset.tool).toBe(tool.name);
    expect(cell.querySelector("[data-command-heading]")?.textContent).toContain(tool.label);
    expect(cell.querySelector("[data-tool-bullet]")).toBeTruthy();
    expect(cell.querySelector("[data-tool-duration]")).toBeNull();
    fireEvent.click(within(cell).getByRole("button"));
    const content = cell.textContent ?? "";
    expect(content).not.toContain("{}");
    for (const line of STRUCTURED_OUTPUT.has(tool.name) ? [STRUCTURED_OUTPUT.get(tool.name) ?? ""] : tool.output.slice(0, 3)) {
      if (line.startsWith("Status: ") || line === leftRunning(67) || tool.changes) continue;
      expect(content).toContain(line.trim());
    }
    if (Object.keys(tool.arguments).length === 0) expect(within(cell).queryByRole("button", {name: "Recorded input"})).toBeNull();
    if (tool.name === "http_request") expect(within(cell).getByText("HTTP 200", {exact: true})).toBeTruthy();
    if (tool.name === "run_command") expect(within(cell).getByText(/recorded · session 67/)).toBeTruthy();
    if (tool.changes) expect([...cell.querySelectorAll("[data-changed-file]")].map(file => file.textContent))
      .toEqual(tool.changes.map(file => file.path));
  }
});

it("replays Linkwarden’s captured approval and restore sequence in order", () => {
  const privateCases = privateToolNames.map(name => ({name, label: "", arguments: {key: "private_fixture"}, output: ["private_fixture"]}));
  renderTrace(savedToolTrace([...linkwardenToolCases, ...privateCases]));
  expect(cells().map(cell => cell.dataset.tool)).toEqual(linkwardenToolCases.map(call => call.name));
  const evidence = cells().map(cell => {
    fireEvent.click(within(cell).getByRole("button"));
    return cell.textContent ?? "";
  });
  expect(evidence[0]).toContain("github is already available to this fleet");
  expect(evidence[1]).toContain(restoreCommand);
  expect(evidence[1]).toContain("rc=6");
  expect(evidence[2]).toContain("exit 1");
  expect(evidence[3]).toContain("Interrupted");
  expect(evidence[4]).toContain("session 67");
  expect(evidence[5]).toContain("1 test passed");
  expect(evidence[6]).toContain("CAUSE.md");
  expect(evidence[7]).toContain("Every 30 minutes");
  expect(evidence[8]).toContain("Linkwarden PR #11");
  expect(evidence[9]).toContain("The pull request head changed during validation");
  expect(screen.queryByText("private_fixture")).toBeNull();
});

it("puts the native upstream error status and recorded failure in one footer", () => {
  renderTrace(savedToolTrace([{name: "http_request", label: "", arguments: {}, status: "failed",
    output: ["[upstream_status] Status: 403", "Response Body:", "Denied"]}]));
  const [cell] = cells();
  if (!cell) throw new Error("Missing HTTP tool cell");
  fireEvent.click(within(cell).getByRole("button"));
  expect(cell.querySelector("[data-command-outcome]")?.textContent).toBe("Recovered HTTP 403");
  expect(cell.textContent).toContain("Denied");
  expect(cell.textContent).not.toContain("upstream_status");
});

it("keeps MCP resource lists compact and counts only readable results", () => {
  const cases = [
    ["list_mcp_resources", 'docs: {"uri":"docs://guide","name":"Guide"}', "docs · docs://guide · Guide", "1 resource"],
    ["list_mcp_resource_templates", 'docs: {"uriTemplate":"docs://{id}","name":"Page"}', "docs · docs://{id} · Page", "1 template"],
    ["list_mcp_resources", 'docs: {"uri":"docs://guide"}', "docs · docs://guide", "1 resource"],
    ["list_mcp_resources", "Unavailable", "Unavailable", ""],
    ["list_mcp_resources", "docs: null", "docs: null", ""],
    ["list_mcp_resources", 'docs: {"uri":""}', 'docs: {"uri":""}', ""],
    ["list_mcp_resources", "docs: incomplete", "docs: incomplete", ""],
  ] as const;
  renderTrace(savedToolTrace(cases.map(([name, line]) => ({name, label: "", arguments: {server: "docs"}, output: [line]}))));
  const rendered = cells();
  expect(rendered).toHaveLength(cases.length);
  for (const [index, [, , text, count]] of cases.entries()) {
    const cell = rendered[index];
    if (!cell) throw new Error("Missing resource list");
    fireEvent.click(within(cell).getByRole("button"));
    expect(cell.querySelector("[data-command-heading]")?.textContent).toContain("docs");
    expect(cell.querySelector("[data-dashboard-panel]")).toBeNull();
    const rows = [...cell.querySelectorAll("[data-compact-result] p")].map(p => p.textContent);
    expect(rows).toEqual(count ? [text, count] : [text]);
    expect(!!within(cell).queryByRole("button", {name: "Show all"})).toBe(!!count);
    expect(within(cell).queryByText("Recorded input")).toBeNull();
    expect(within(cell).getByRole("button", {name: "Copy output"})).toBeTruthy();
  }
});

it("counts a complete resource list but never counts a cut or paginated preview", () => {
  const output = ["docs://one", "docs://two"];
  const trace = savedToolTrace([output, [...output, "docs://three", "docs://four"], output].map(lines =>
    ({name: "list_mcp_resources", label: "", arguments: {server: "docs"}, output: lines})));
  renderTrace({calls: trace.calls.map((call, index) => index === 2 ? {...call, output_tail: "docs://last"} : call)});
  const rows = cells().map(cell => {
    fireEvent.click(within(cell).getByRole("button"));
    return [...cell.querySelectorAll("[data-compact-result] p")].map(p => p.textContent);
  });
  expect(rows).toEqual([[...output, "2 resources"], [...output, "docs://three", "+1 line"], [...output, "… output continues"]]);
});

it("keeps the requested direction visible when a task input fails", () => {
  const text = "Check the latest pull request head.";
  renderTrace(savedToolTrace([{name: "task_input", label: "", arguments: {text}, status: "failed", output: ["Task paused"]}]));
  const [cell] = cells();
  if (!cell) throw new Error("Missing failed task input");
  fireEvent.click(within(cell).getByRole("button"));
  expect(within(cell).getByText(text)).toBeTruthy();
  expect(cell.textContent).toContain("Task paused");
  expect(cell.querySelector("[data-command-outcome]")?.textContent).toContain("Recovered");
});
