import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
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
