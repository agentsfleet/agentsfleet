import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { sampleMcpServer } from "../e2e/fixtures/mcp-browser-actions";

export const server = sampleMcpServer;
export const workspace = "0199a801-1000-7000-8000-000000000001";
export const notion: ConnectorCatalogEntry = {id: "notion-mcp", display_name: "Notion", description: "Search and edit pages", keywords: ["docs"],
  retired: false, connected: false, configured: true, label: null};
const actionMocks = vi.hoisted(() => ({refresh: vi.fn(), add: vi.fn(), edit: vi.fn(), remove: vi.fn(), probe: vi.fn(), disconnect: vi.fn()}));
export const actions = actionMocks;
vi.mock("next/navigation", () => ({useRouter: () => ({refresh: actions.refresh})}));
vi.mock("@/app/(dashboard)/settings/apps/mcp-actions", () => ({addMcpServer: actions.add, editMcpServer: actions.edit, removeMcpServer: actions.remove, testMcpServer: actions.probe}));
vi.mock("@/app/(dashboard)/settings/apps/connector-actions", () => ({disconnectConnectorAction: actions.disconnect}));
beforeEach(() => {
  vi.resetAllMocks();
  actions.add.mockResolvedValue({ok: true, data: server});
  actions.edit.mockResolvedValue({ok: true, data: {...server, enabled: true}});
  actions.probe.mockResolvedValue({ok: true, data: {connected: true}});
  actions.remove.mockResolvedValue({ok: true});
});
afterEach(cleanup);
export function button(name: string) {return screen.getByRole("button", {name});}
export async function click(element: HTMLElement) {await act(async () => {fireEvent.click(element);});}
export function change(label: string, value: string) {fireEvent.change(screen.getByLabelText(label, {exact: true}), {target: {value}});}
