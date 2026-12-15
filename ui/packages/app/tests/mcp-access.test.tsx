import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { FleetMcpAccess } from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/components/FleetMcpAccess";
import { listMcpServers, type McpServer } from "@/lib/api/mcp-servers";

vi.mock("@/lib/auth/credential", () => ({requireCredential: async () => "session"}));
vi.mock("@/lib/api/mcp-servers", () => ({listMcpServers: vi.fn()}));
vi.mock("@/components/domain/fleet/FleetListSections", () => ({
  FleetListSections: ({mcpAccess}: {mcpAccess?: React.ReactNode}) => <>{mcpAccess}</>,
}));
it("shows enabled workspace entries and handles missing or unavailable connections", async () => {
  vi.mocked(listMcpServers).mockResolvedValue({items: [
    {id:"1",display_name:"Notion",enabled:true}, {id:"2",display_name:"Private",enabled:false},
    {id:"3",display_name:"Sentry",enabled:true},
  ] as McpServer[]});
  const section = () => FleetMcpAccess({workspace:"test-workspace"});
  const view = render(await section());
  expect(screen.getAllByRole("listitem").map(row => row.textContent)).toEqual(["NotionMCP", "SentryMCP"]);
  expect(screen.getAllByText("MCP")).toHaveLength(2);
  expect(screen.queryByText("Private")).toBeNull();
  expect(screen.getByRole("link").getAttribute("href")).toBe("/w/test-workspace/integrations");
  vi.mocked(listMcpServers).mockResolvedValue({items: []});
  view.rerender(await section());
  expect(view.container.textContent).toBe("");
  vi.mocked(listMcpServers).mockRejectedValue(new Error("unavailable"));
  view.rerender(await section());
  expect(screen.getByText("MCP connections unavailable.")).toBeTruthy();
});
