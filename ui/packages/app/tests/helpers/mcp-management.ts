import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { sampleMcpServer } from "../e2e/fixtures/mcp-browser-actions";

export const server = sampleMcpServer;
export const workspace = "review-workspace";
export const notion: ConnectorCatalogEntry = {id: "notion-mcp", archetype: "oauth2", display_name: "Notion", description: "Search and edit pages", keywords: ["docs"],
  retired: false, connected: false, configured: true, label: null};
const actionMocks = vi.hoisted(() => ({names: vi.fn(), refresh: vi.fn(), add: vi.fn(), edit: vi.fn(), remove: vi.fn(), probe: vi.fn(), disconnect: vi.fn()}));
export const actions = actionMocks;
vi.mock("next/navigation", () => ({useRouter: () => ({refresh: actions.refresh})}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/integrations/mcp-actions", () => ({mcpSecretNames: actions.names, addMcpServer: actions.add, editMcpServer: actions.edit, removeMcpServer: actions.remove, testMcpServer: actions.probe}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/integrations/connector-actions", () => ({disconnectConnectorAction: actions.disconnect}));
beforeEach(() => {
  vi.resetAllMocks();
  actions.names.mockResolvedValue([{name: "MY_TOKEN", host: null}]);
  actions.add.mockResolvedValue({ok: true, data: server});
  actions.edit.mockResolvedValue({ok: true, data: {...server, enabled: true}});
  actions.probe.mockResolvedValue({ok: true, data: {connected: true}});
  actions.remove.mockResolvedValue({ok: true});
});
afterEach(cleanup);
export function button(name: string) {return screen.getByRole("button", {name});}
export async function click(element: HTMLElement) {await act(async () => {fireEvent.click(element);});}
export function change(label: string, value: string) {fireEvent.change(screen.getByLabelText(label, {exact: true}), {target: {value}});}
