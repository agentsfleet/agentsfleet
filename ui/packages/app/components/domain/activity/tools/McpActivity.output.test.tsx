import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FleetScopeProvider } from "@/components/domain/conversation/stream/FleetScope";
import { McpActivity } from "./McpActivity";

afterEach(() => {cleanup(); vi.unstubAllGlobals();});

it("can read a tool description cut within one line without exposing credentials", async () => {
  const output = "mcp__jira__find: " + "x".repeat(2300) + " Important ending\nAuthorization: private\nThese tools are offered from your next step.";
  const read = vi.fn(async () => Response.json({output}));
  vi.stubGlobal("fetch", read);
  const view = render(<FleetScopeProvider workspaceId="workspace" fleetId="fleet">
    <McpActivity name="tool_search" turnId="turn" settled outcome={{callId: "call", outputHead: output.slice(0, 1021) + "…",
      outputTail: "…" + output.slice(-1021), outputLineCount: 3}} /></FleetScopeProvider>);
  expect(read).not.toHaveBeenCalled();
  expect(view.container.textContent).not.toContain("Important ending");
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  expect(await screen.findByText(/Important ending/)).toBeTruthy();
  expect(view.container.textContent).not.toContain("private");
  expect(read).toHaveBeenCalledExactlyOnceWith(expect.stringContaining("/workspaces/workspace/fleets/fleet/turns/turn/items/call"), expect.anything());
});
