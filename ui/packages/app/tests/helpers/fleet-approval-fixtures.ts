import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, vi } from "vitest";

export const mocks = {
  read: vi.fn(), list: vi.fn(), check: vi.fn(), deny: vi.fn(), approve: vi.fn(), answer: vi.fn(), refresh: vi.fn(), capture: vi.fn(),
};
vi.mock("@/lib/actions/fleet-approvals", () => ({
  readApprovalAction: mocks.read, listApprovalsAction: mocks.list, checkApprovalStatusAction: mocks.check, denyApprovalAction: mocks.deny,
  approveApprovalAction: mocks.approve, answerApprovalAction: mocks.answer,
}));
vi.mock("next/navigation", () => ({useRouter: () => ({refresh: mocks.refresh})}));
vi.mock("@/lib/analytics/posthog", () => ({captureProductEvent: mocks.capture}));

export const PROPS = {workspaceId: "workspace", fleetId: "fleet", revision: 1, count: 1, href: "/w/workspace/fleets/fleet#fleet-approvals"};
export const GATE = {
  gate_id: "gate-one", workspace_id: PROPS.workspaceId, fleet_id: PROPS.fleetId, status: "pending", gate_type: "destructive_action",
  proposed_action: "Publish runner image", tool_name: "registry", action_name: "publish", blast_radius: "Production registry · Release tag",
};
export const ACCESS = {...GATE, gate_type: "access_restore", proposed_action: "restore access to the workspace secret sentry", evidence: {service: "sentry"}};

type ListedGate = typeof GATE & {fleet_name?: string; detail?: string; evidence?: Record<string, unknown>; expires_at?: string};

export function page(items: ListedGate[] = [GATE]) {
  return {ok: true, data: {items, next_cursor: null}};
}

export async function openRequest(label = "Pending") {
  const state = await screen.findByText(label, {selector: "summary span"});
  const summary = state.closest("summary");
  if (!summary) throw new Error("The approval status is missing its disclosure.");
  fireEvent.click(summary);
  await waitFor(() => expect(summary.nextElementSibling).not.toBeNull());
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.list.mockReset().mockResolvedValue(page());
  mocks.read.mockReset();
  mocks.check.mockReset();
  mocks.deny.mockReset();
  mocks.approve.mockReset();
  mocks.answer.mockReset();
});
afterEach(cleanup);
