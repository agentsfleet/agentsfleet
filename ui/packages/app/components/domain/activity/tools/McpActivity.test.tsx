import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { isMcpActivity, McpActivity } from "./McpActivity";

vi.mock("./use-tool-call-read", () => ({useToolCallRead: vi.fn()}));
afterEach(cleanup);

it("shows named discoveries, and says which one it hides instead of dropping it", () => {
  const view = render(<McpActivity name="tool_search" args={{query:"issues"}} outcome={{
    outputHead:"mcp__test__find: Find issues\nmcp__test__read · Read issues\nmcp__test__key: Authorization: private\nFooter",
  }} />);
  expect(screen.getAllByRole("listitem").map(item => item.textContent)).toEqual([
    "mcp__test__find: Find issues", "mcp__test__read · Read issues", "[line hidden: it may hold a secret]"]);
  expect(view.container.textContent).not.toContain("private");
  expect(screen.getByText("issues")).toBeTruthy();
  view.rerender(<McpActivity name="tool_search" args={{query:"Bearer secret"}} />);
  expect(view.container.textContent).toBe("[hidden: it may hold a secret]");
  view.rerender(<McpActivity name="tool_search" />);
  expect(view.container.textContent).toBe("");
});
it("counts the tools a search found past the ones it kept, and reads them all on demand", async () => {
  const { FleetScopeProvider } = await import("../../conversation/stream/FleetScope");
  const { useToolCallRead } = await import("./use-tool-call-read");
  const tool = (n: number) => `mcp__jira__tool_${n}: Does ${n}`;
  const lines = [...Array.from({length: 14}, (_, n) => tool(n)), "These tools are loaded."];
  const search = (outcome: object) => <FleetScopeProvider workspaceId="workspace" fleetId="fleet">
    <McpActivity name="tool_search" turnId="turn" settled args={{query: "jira"}} outcome={{callId: "call", ...outcome}} /></FleetScopeProvider>;
  const edges = {outputHead: lines.slice(0, 5).join("\n") + "\n", outputTail: lines.slice(-5).join("\n"), outputLineCount: 15};
  const view = render(search(edges));
  expect(screen.getAllByRole("listitem")).toHaveLength(9);
  expect(screen.getByText("5 more tools")).toBeTruthy();
  vi.mocked(useToolCallRead).mockReturnValue({kind: "full", call: {args: undefined, argsTruncated: false, changes: [], outputTruncated: false, output: lines.join("\n")}});
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  expect(view.container.textContent).toContain(tool(7));
  // One tool short, and a description over several lines: no number is claimed.
  view.rerender(search({...edges, outputTail: lines.slice(-4).join("\n"), outputLineCount: 10}));
  expect(screen.getByText("1 more tool")).toBeTruthy();
  view.rerender(search({...edges, outputHead: "mcp__jira__find: Finds\nan issue\nby its key\n"}));
  expect(screen.getByText("More was found than is shown here.")).toBeTruthy();
  // Everything was kept: nothing is missing, so nothing is said.
  view.rerender(search({outputHead: lines.slice(-3).join("\n"), outputLineCount: 3}));
  expect(view.container.textContent).not.toMatch(/more/i);
  expect(screen.queryByRole("button")).toBeNull();
});

it("can read a tool description cut within one line without exposing credentials", async () => {
  const { FleetScopeProvider } = await import("../../conversation/stream/FleetScope");
  const { useToolCallRead } = await import("./use-tool-call-read");
  const output = "mcp__jira__find: " + "x".repeat(2300) + " Important ending\nAuthorization: private\nThese tools are offered from your next step.";
  const read = vi.mocked(useToolCallRead);
  read.mockReturnValue({kind: "full", call: {args: undefined, argsTruncated: false, changes: [], outputTruncated: false, output}});
  const view = render(<FleetScopeProvider workspaceId="workspace" fleetId="fleet">
    <McpActivity name="tool_search" turnId="turn" settled outcome={{callId: "call", outputHead: output.slice(0, 1021) + "…",
      outputTail: "…" + output.slice(-1021), outputLineCount: 3}} /></FleetScopeProvider>);
  expect(read).not.toHaveBeenCalled();
  expect(view.container.textContent).not.toContain("Important ending");
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  expect(view.container.textContent).toContain("Important ending");
  expect(view.container.textContent).not.toContain("private");
  expect(read).toHaveBeenCalledExactlyOnceWith({workspaceId: "workspace", fleetId: "fleet"}, "turn", "call");
});

it("formats a namespaced call and names what it hides in structured and text output", () => {
  const view = render(<McpActivity name="mcp__docs__find_docs" args={{headers: {key:"private"}, query:"public", id:4, value:"Bearer private"}}
    outcome={{outputHead:'{"title":"Result title","access_token":"private"}'}} />);
  expect(view.container.textContent).toContain("docs · find docs");
  expect(view.container.textContent).toContain("Result title");
  expect(view.container.textContent).toContain('"access_token": "[hidden: it may hold a secret]"');
  expect(view.container.textContent).not.toContain("private");
  view.rerender(<McpActivity name="mcp__docs__find_docs" outcome={{outputHead:"Authorization: private\nOne record found"}} />);
  expect(view.container.textContent).toContain("[line hidden: it may hold a secret]\nOne record found");
  expect(view.container.textContent).not.toContain("private");
  view.rerender(<McpActivity name="mcp__docs__find_docs" />);
  expect(screen.queryByText("Result")).toBeNull();
  expect(isMcpActivity("tool_search")).toBe(true);
  expect(isMcpActivity("mcp__docs__find_docs")).toBe(true);
  expect(isMcpActivity("file_read")).toBe(false);
});

it("reads the full result on demand and applies the same credential filtering to every view", async () => {
  const { FleetScopeProvider } = await import("../../conversation/stream/FleetScope");
  const { useToolCallRead } = await import("./use-tool-call-read");
  const read = vi.mocked(useToolCallRead);
  const result = (tail?: string) => <FleetScopeProvider workspaceId="workspace" fleetId="fleet">
    <McpActivity name="mcp__docs__find" turnId="turn" settled outcome={{callId:"call", outputTail:tail, outputLineCount:12}} />
  </FleetScopeProvider>;
  const view = render(result("Last line\nAuthorization: private"));
  fireEvent.click(screen.getByText("Result"));
  expect(view.container.textContent).toContain("Last line\n[line hidden: it may hold a secret]");
  expect(read).not.toHaveBeenCalled();
  read.mockReturnValue(null);
  fireEvent.click(screen.getByRole("button", {name:"Show all"}));
  expect(screen.getByRole("status")).toBeTruthy();
  expect(read).toHaveBeenCalledWith({workspaceId:"workspace", fleetId:"fleet"}, "turn", "call");
  read.mockReturnValue({kind:"not-kept"});
  view.rerender(result());
  expect(screen.getByText("Full output is unavailable.")).toBeTruthy();
  for (const outputTruncated of [true, false]) {
    read.mockReturnValue({kind:"full", call:{args:undefined, argsTruncated:false, changes:[], outputTruncated,
      output:'{"title":"Full record","access_token":"private"}'}});
    view.rerender(result());
    expect(view.container.textContent).toContain("Full record");
    expect(view.container.textContent).not.toContain("private");
    expect(Boolean(screen.queryByText("The output was cut short."))).toBe(outputTruncated);
  }
  fireEvent.click(screen.getByRole("button", {name:"Show less"}));
  expect(view.container.textContent).not.toContain("Full record");
});
