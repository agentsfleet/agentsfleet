import type { ApprovalsListResponse, ResolveOutcome } from "@/lib/api/approvals";
import type { ActionResult } from "@/lib/actions/with-token";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import { ACCESS, GATE, PROPS, mocks, openRequest, page } from "@/tests/helpers/fleet-approval-fixtures";
import { WorkApprovals } from "@/components/domain/conversation/summary/WorkContextSections";
import { FleetApprovalSummary } from "./FleetApprovalSummary";

it("shows one pending action and reveals its scope and approval control", async () => {
  mocks.list.mockResolvedValue(page([{...GATE, evidence: {}}]));
  render(<FleetApprovalSummary {...PROPS} />);
  expect(await screen.findByText(GATE.proposed_action)).toBeTruthy();
  expect(mocks.list).toHaveBeenCalledWith("workspace", {fleetId: "fleet", status: "pending", limit: 1});
  expect(screen.queryByRole("link")).toBeNull();
  expect(screen.queryByText(GATE.blast_radius)).toBeNull();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  expect(screen.queryByRole("button", {name: "Deny"})).toBeNull();
  await openRequest();
  expect(screen.getByText(GATE.blast_radius)).toBeTruthy();
  expect(screen.getByText("registry · publish")).toBeTruthy();
  expect(screen.getAllByRole("button").map(button => button.textContent)).toEqual(["Approve"]);
  expect(mocks.approve).not.toHaveBeenCalled();
});

it.each([
  {...GATE, workspace_id: "another-workspace"}, {...GATE, fleet_id: "another-fleet"}, {...GATE, status: "approved"}, {...GATE, status: "answered"}, {bad: true},
])("never exposes actions for mismatched or malformed gate data %#", async gate => {
  mocks.list.mockResolvedValue({ok: true, data: {items: [gate], next_cursor: null}});
  render(<FleetApprovalSummary {...PROPS} />);
  expect(await screen.findByText("Request details unavailable.")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
});

it("keeps failed reads distinct from an empty inbox and retries explicitly", async () => {
  mocks.list.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(page([]));
  render(<FleetApprovalSummary {...PROPS} />);
  const unavailable = await screen.findByText("Request details unavailable.");
  expect(unavailable.closest("details")).toHaveProperty("open", false);
  fireEvent.click(unavailable);
  fireEvent.click(await screen.findByRole("button", {name: "Try again"}));
  await waitFor(() => expect(screen.queryByRole("region", {name: "Needs your approval"})).toBeNull());
  expect(mocks.list).toHaveBeenCalledTimes(2);
});

it("keeps the open approval button mounted while refreshing the same request", async () => {
  const refreshed = Promise.withResolvers<ReturnType<typeof page>>();
  mocks.list.mockResolvedValueOnce(page([ACCESS])).mockReturnValueOnce(refreshed.promise);
  const scope = {...PROPS, subject: "operator"};
  const view = render(<WorkApprovals scope={scope} approvals={{count: 1, href: PROPS.href}} />);
  await openRequest();
  const approve = screen.getByRole("button", {name: "Approve"});

  view.rerender(<WorkApprovals scope={{...scope, revision: 2}} approvals={{count: 1, href: PROPS.href}} />);
  await waitFor(() => expect(mocks.list).toHaveBeenCalledTimes(2));
  expect(screen.getByRole("button", {name: "Approve"})).toBe(approve);
  expect(approve).toHaveProperty("disabled", false);
  await act(async () => refreshed.resolve(page([ACCESS])));
  expect(screen.getByRole("button", {name: "Approve"})).toBe(approve);
});

it("clears actions on authorization refusal and ignores a superseded read", async () => {
  const old = Promise.withResolvers<ActionResult<ApprovalsListResponse>>();
  mocks.list.mockReturnValueOnce(old.promise).mockResolvedValueOnce({ok: false, status: 403, error: "Forbidden"});
  const view = render(<FleetApprovalSummary {...PROPS} />);
  view.rerender(<FleetApprovalSummary {...PROPS} revision={2} />);
  expect(await screen.findByText("Request details unavailable.")).toBeTruthy();
  await act(async () => old.reject(new Error("late response")));
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  await waitFor(() => expect(mocks.list).toHaveBeenCalledTimes(2));
});

it("uses the recorded tool action when a proposed title and blast radius are absent", async () => {
  mocks.list.mockResolvedValue(page([{...GATE, proposed_action: "", blast_radius: ""}]));
  render(<FleetApprovalSummary {...PROPS} />);
  expect(await screen.findByText("registry:publish")).toBeTruthy();
  expect(screen.queryByText(GATE.blast_radius)).toBeNull();
});

it("replaces a resolved request after a gate hint even when one request still remains", async () => {
  render(<FleetApprovalSummary {...PROPS} />).rerender(<FleetApprovalSummary {...PROPS} revision={2} />);
  expect(await screen.findByText(GATE.proposed_action)).toBeTruthy();
  const stale = Promise.withResolvers<ActionResult<ApprovalsListResponse>>();
  mocks.list.mockReturnValueOnce(stale.promise).mockResolvedValueOnce(page([{...GATE, gate_id: "gate-two", proposed_action: "Publish release notes"}]));
  cleanup();
  const view = render(<FleetApprovalSummary {...PROPS} />);
  view.rerender(<FleetApprovalSummary {...PROPS} revision={2} />);
  expect(await screen.findByText("Publish release notes")).toBeTruthy();
  await act(async () => stale.resolve(page() as ActionResult<ApprovalsListResponse>));
  expect(screen.queryByText(GATE.proposed_action)).toBeNull();
  await openRequest();
  expect(screen.getByRole("button", {name: "Approve"}).closest("[data-approval-gate]")?.getAttribute("data-approval-gate")).toBe("gate-two");
});

it("discovers the first gate even when the rendered pending count was zero", async () => {
  mocks.list.mockResolvedValueOnce(page([])).mockResolvedValueOnce(page());
  const view = render(<FleetApprovalSummary {...PROPS} count={0} />);
  await waitFor(() => expect(mocks.list).toHaveBeenCalledTimes(1));
  expect(screen.queryByRole("region", {name: "Needs your approval"})).toBeNull();
  view.rerender(<FleetApprovalSummary {...PROPS} count={0} revision={2} />);
  expect(await screen.findByText(GATE.proposed_action)).toBeTruthy();
  await openRequest();
  expect(screen.getByRole("button", {name: "Approve"})).toBeTruthy();
});

it("keeps an unavailable inbox distinct from confirmed zero pending approvals", async () => {
  mocks.list.mockResolvedValue({ok: false, status: 503, error: "Unavailable"});
  render(<FleetApprovalSummary {...PROPS} count={0} />);
  expect(await screen.findByRole("region", {name: "Approvals"})).toBeTruthy();
  fireEvent.click(screen.getByText("Request details unavailable."));
  expect(screen.getByRole("button", {name: "Try again"})).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
});

it("refreshes approval details when the pending count changes without a stream hint", async () => {
  mocks.list.mockResolvedValueOnce(page([])).mockResolvedValueOnce(page());
  const scope = {...PROPS, subject: "account"};
  const view = render(<WorkApprovals scope={scope} approvals={{count: 0, href: PROPS.href}} />);
  await waitFor(() => expect(mocks.list).toHaveBeenCalledTimes(1));
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  view.rerender(<WorkApprovals scope={scope} approvals={{count: 1, href: PROPS.href}} />);
  expect(await screen.findByText(GATE.proposed_action)).toBeTruthy();
  expect(mocks.list).toHaveBeenCalledTimes(2);
});

it("opens the fleet when a scoped reader is unavailable", () => {
  render(<WorkApprovals approvals={{count: 1, href: PROPS.href}} />);
  expect(screen.getByRole("link", {name: "Open fleet with 1 pending approval"}).getAttribute("href")).toBe(PROPS.href);
  expect(mocks.list).not.toHaveBeenCalled();
});

it("approves the exact request directly and reads the next pending request on demand", async () => {
  mocks.approve.mockResolvedValue({ok: true, data: {kind: "resolved", data: {
    gate_id: "gate-one", action_id: "publish", outcome: "approved", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "reviewer",
  }}});
  mocks.list.mockResolvedValueOnce(page()).mockResolvedValueOnce(page([{...GATE, gate_id: "gate-two", proposed_action: "Publish release notes"}]));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  expect(mocks.approve).toHaveBeenCalledWith("workspace", "gate-one", undefined);
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  expect(mocks.deny).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Check remaining requests"}));
  expect(await screen.findByText("Publish release notes")).toBeTruthy();
  await openRequest();
  expect(screen.getByRole("button", {name: "Approve"})).toBeTruthy();
});

it("retains a pending decision and its receipt through a count and stream revision update", async () => {
  const receipt = Promise.withResolvers<ActionResult<ResolveOutcome>>();
  mocks.approve.mockReturnValue(receipt.promise);
  mocks.list.mockResolvedValueOnce(page()).mockResolvedValueOnce(page([]));
  const scope = {...PROPS, subject: "operator"};
  const view = render(<WorkApprovals scope={scope} approvals={{count: 1, href: PROPS.href}} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  view.rerender(<WorkApprovals scope={{...scope, revision: 2}} approvals={{count: 0, href: PROPS.href}} />);
  await waitFor(() => expect(mocks.list).toHaveBeenCalledTimes(2));
  expect(screen.getByRole("button", {name: "Approve"})).toHaveProperty("disabled", true);
  await act(async () => receipt.resolve({ok: true, data: {kind: "resolved", data: {
    gate_id: "gate-one", action_id: "publish", outcome: "approved", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "operator",
  }}}));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(mocks.approve).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
});

it("drops a pending decision and its late receipt when a refreshed read revokes access", async () => {
  const receipt = Promise.withResolvers<ActionResult<ResolveOutcome>>();
  mocks.approve.mockReturnValue(receipt.promise);
  mocks.list.mockResolvedValueOnce(page()).mockResolvedValueOnce({ok: false, status: 403, error: "Forbidden"});
  const view = render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  view.rerender(<FleetApprovalSummary {...PROPS} revision={2} />);
  await screen.findByText("Request details unavailable.");
  await act(async () => receipt.resolve({ok: true, data: {kind: "resolved", data: {
    gate_id: "gate-one", action_id: "publish", outcome: "approved", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "operator",
  }}}));
  expect(screen.queryByText("Request approved.")).toBeNull();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  expect(mocks.capture).not.toHaveBeenCalled();
});
