import type { ActionResult } from "@/lib/actions/with-token";
import type { CheckedApproval } from "@/lib/api/approval-resolution";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ACCESS, GATE, PROPS, mocks, openRequest, page } from "@/tests/helpers/fleet-approval-fixtures";
import { WorkApprovals } from "../conversation/summary/WorkContextSections";
import { FleetApprovalSummary } from "./FleetApprovalSummary";

const gate = {...ACCESS, action_id: "publish"};
const identity = {gate_id: gate.gate_id, workspace_id: gate.workspace_id, fleet_id: gate.fleet_id, action_id: gate.action_id};
const receipt = {gate_id: gate.gate_id, action_id: "publish", outcome: "approved", resolved_at: "2026-11-12T10:00:00Z",
  resolved_by: "another-reviewer", resolved_by_name: "Release reviewer"} as const;
const decided = {ok: true, data: {kind: "decided", receipt}} as const;
const button = (label: string) => screen.getByRole("button", {name: label});

async function loseDecision() {
  mocks.deny.mockRejectedValueOnce(new Error("Response lost"));
  await openRequest();
  fireEvent.change(screen.getByLabelText("Reason (optional)"), {target: {value: "Review the release"}});
  fireEvent.click(button("Deny"));
  await screen.findByText("Unconfirmed", {selector: "summary span"});
  expect(button("Deny")).toHaveProperty("disabled", true);
  expect(screen.queryByRole("button", {name: "Check remaining requests"})).toBeNull();
}

it("checks the original gate while another request waits, and shows the recorded actor without submitting again", async () => {
  mocks.list.mockResolvedValueOnce(page([gate])).mockResolvedValueOnce(page([{...GATE, gate_id: "next", proposed_action: "Next request"}]));
  const reading = Promise.withResolvers<ActionResult<CheckedApproval>>();
  mocks.check.mockReturnValue(reading.promise);
  const refreshAccess = vi.fn();
  render(<FleetApprovalSummary {...PROPS} onResolved={refreshAccess} />);
  await loseDecision();
  fireEvent.click(button("Check status"));
  fireEvent.click(button("Checking status…"));
  expect(mocks.check).toHaveBeenCalledExactlyOnceWith(identity);
  expect(mocks.list).toHaveBeenCalledTimes(1);
  await act(async () => reading.resolve(decided));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(screen.getByText("Release reviewer").getAttribute("title")).toBe(receipt.resolved_by);
  expect(mocks.approve).not.toHaveBeenCalled();
  expect(mocks.deny).toHaveBeenCalledTimes(1);
  expect(mocks.capture).not.toHaveBeenCalled();
  expect(refreshAccess).toHaveBeenCalledExactlyOnceWith(gate.fleet_id);
  fireEvent.click(button("Check remaining requests"));
  expect(await screen.findByText("Next request")).toBeTruthy();
});

it.each(["pending", "timed_out"] as const)("returns a %s gate to the original controls with the operator’s note", async status => {
  mocks.list.mockResolvedValue(page([gate]));
  mocks.check.mockResolvedValue({ok: true, data: {kind: "open", status}});
  render(<FleetApprovalSummary {...PROPS} />);
  await loseDecision();
  fireEvent.click(button("Check status"));
  await screen.findByText("This request is still awaiting a decision.");
  expect(screen.getByText(status === "pending" ? "Pending" : "Deadline passed", {selector: "summary span"})).toBeTruthy();
  expect(button("Deny")).toHaveProperty("disabled", false);
  expect(screen.getByLabelText("Reason (optional)")).toHaveProperty("value", "Review the release");
  expect(mocks.list).toHaveBeenCalledTimes(1);
  expect(mocks.deny).toHaveBeenCalledTimes(1);
});

it.each([401, 403, 404])("clears cached details on %i and restores them only after an authorized read", async status => {
  mocks.list.mockResolvedValue(page([gate]));
  mocks.check.mockResolvedValueOnce({ok: false, status, error: "Unavailable"})
    .mockRejectedValueOnce(new Error("Offline")).mockResolvedValueOnce(decided);
  render(<FleetApprovalSummary {...PROPS} />);
  await loseDecision();
  fireEvent.click(button("Check status"));
  await screen.findByText(/check your sign-in/i);
  expect(screen.queryByText(gate.proposed_action)).toBeNull();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  fireEvent.click(button("Check status"));
  await waitFor(() => expect(button("Check status")).toHaveProperty("disabled", false));
  expect(screen.queryByText(gate.proposed_action)).toBeNull();
  fireEvent.click(button("Check status"));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(mocks.capture).not.toHaveBeenCalled();
});

it("can check the original gate again after a timeout or unavailable status read", async () => {
  mocks.list.mockResolvedValue(page([gate]));
  mocks.check.mockResolvedValueOnce({ok: false, status: 408, errorCode: "TIMEOUT", error: "Request timed out"})
    .mockResolvedValueOnce({ok: false, status: 503, error: "Unavailable"})
    .mockRejectedValueOnce(new Error("Disconnected")).mockResolvedValueOnce(decided);
  render(<FleetApprovalSummary {...PROPS} />);
  await loseDecision();
  for (let attempt = 0; attempt < 3; attempt++) {
    fireEvent.click(button("Check status"));
    await waitFor(() => expect(button("Check status")).toHaveProperty("disabled", false));
    expect(screen.getByRole("alert").textContent).toMatch(/confirm this request’s status/);
    expect(button("Approve")).toHaveProperty("disabled", true);
  }
  fireEvent.click(button("Check status"));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
});

it.each(["resolve", "reject"])("ignores a late status read when the signed-in scope changes (%s)", async completion => {
  mocks.list.mockResolvedValueOnce(page([gate])).mockResolvedValueOnce(page([]));
  const late = Promise.withResolvers<ActionResult<CheckedApproval>>();
  mocks.check.mockReturnValue(late.promise);
  const scope = {...PROPS, subject: "original user"};
  const approvals = {count: 1, href: PROPS.href};
  const view = render(<WorkApprovals scope={scope} approvals={approvals} />);
  await loseDecision();
  fireEvent.click(button("Check status"));
  view.rerender(<WorkApprovals scope={{...scope, subject: "new user"}} approvals={approvals} />);
  await waitFor(() => expect(screen.queryByText(gate.proposed_action)).toBeNull());
  await act(async () => completion === "resolve" ? late.resolve(decided) : late.reject(new Error("Lost")));
  expect(screen.queryByText("Request approved.")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(mocks.capture).not.toHaveBeenCalled();
});
