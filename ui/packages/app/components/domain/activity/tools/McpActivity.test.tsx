import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { isMcpActivity, McpActivity } from "./McpActivity";

it("shows named discoveries and omits transport metadata and empty searches", () => {
  const view = render(<McpActivity name="tool_search" args={{query:"issues"}} outcome={{
    outputHead:"mcp__test__find: Find issues\nmcp__test__read · Read issues\nmcp__test__key: Authorization: private\nFooter",
  }} />);
  expect(screen.getAllByRole("listitem")).toHaveLength(2);
  expect(screen.getByText("issues")).toBeTruthy();
  view.rerender(<McpActivity name="tool_search" args={{query:"Bearer secret"}} />);
  expect(view.container.textContent).toBe("");
  view.rerender(<McpActivity name="tool_search" />);
  expect(view.container.textContent).toBe("");
});
it("formats a namespaced call and strips headers from structured and text output", () => {
  const view = render(<McpActivity name="mcp__docs__find_docs" args={{headers: {key:"private"}, query:"public", id:4, value:"Bearer private"}}
    outcome={{outputHead:'{"title":"Result title","access_token":"private"}'}} />);
  expect(view.container.textContent).toContain("docs · find docs");
  expect(view.container.textContent).toContain("Result title");
  expect(view.container.textContent).not.toContain("private");
  view.rerender(<McpActivity name="mcp__docs__find_docs" outcome={{outputHead:"Authorization: private\nOne record found"}} />);
  expect(view.container.textContent).toContain("One record found");
  expect(view.container.textContent).not.toContain("private");
  view.rerender(<McpActivity name="mcp__docs__find_docs" />);
  expect(screen.queryByText("Result")).toBeNull();
  expect(isMcpActivity("tool_search")).toBe(true);
  expect(isMcpActivity("mcp__docs__find_docs")).toBe(true);
  expect(isMcpActivity("file_read")).toBe(false);
});


vi.mock("./use-tool-call-read", () => ({useToolCallRead: vi.fn()}));

it("reads the full result on demand and applies the same credential filtering to every view", async () => {
  const { FleetScopeProvider } = await import("../../conversation/stream/FleetScope");
  const { useToolCallRead } = await import("./use-tool-call-read");
  const read = vi.mocked(useToolCallRead);
  const result = (tail?: string) => <FleetScopeProvider workspaceId="workspace" fleetId="fleet">
    <McpActivity name="mcp__docs__find" turnId="turn" settled outcome={{callId:"call", outputTail:tail, outputLineCount:12}} />
  </FleetScopeProvider>;
  const view = render(result("Last line\nAuthorization: private"));
  fireEvent.click(screen.getByText("Result"));
  expect(screen.getByText("Last line")).toBeTruthy();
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
