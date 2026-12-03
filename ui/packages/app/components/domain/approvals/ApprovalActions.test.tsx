import type { ResolveOutcome } from "@/lib/api/approvals";
import type { ActionResult } from "@/lib/actions/with-token";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import { ACCESS, GATE, PROPS, mocks, openRequest, page } from "@/tests/helpers/fleet-approval-fixtures";
import { FleetApprovalSummary } from "./FleetApprovalSummary";

const QUESTION = {...GATE, gate_id: "question-one", gate_type: "question", proposed_action: "Which region should the rollback target?",
  tool_name: "ask_user", action_name: "ask", blast_radius: ""};
const receipt = (gate_id: string, outcome: string) => ({ok: true, data: {kind: "resolved", data: {
  gate_id, action_id: "ask", outcome, resolved_at: "2026-11-21T10:00:00Z", resolved_by: "reviewer"}}});

it("approving an access card sends one approve", async () => {
  mocks.list.mockResolvedValue(page([ACCESS]));
  mocks.approve.mockResolvedValue({ok: false, status: 403, error: "Only a signed-in person can approve access.", errorCode: "UZ-AUTH-001"});
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  const approve = await screen.findByRole("button", {name: "Approve"});
  expect(screen.getByRole("button", {name: "Deny"})).toBeTruthy();
  expect(screen.getByText("sentry", {selector: "dd"})).toBeTruthy();
  fireEvent.click(approve); fireEvent.click(approve);
  const refusal = await screen.findByRole("alert");
  expect(mocks.approve).toHaveBeenCalledExactlyOnceWith("workspace", "gate-one", undefined);
  expect(mocks.deny).not.toHaveBeenCalled();
  expect(refusal.textContent).toBe("Couldn't approve this request — Only a signed-in person can approve access.");
  expect(screen.getByRole("button", {name: "Approve"})).toHaveProperty("disabled", false);
  expect(screen.queryByText("Request approved.")).toBeNull();
  expect(screen.getByRole("region", {name: "Needs your approval"})).toBeTruthy();
});

it("denies directly, blocks repeat submissions, then shows the confirmed outcome in place", async () => {
  const decision = Promise.withResolvers<ActionResult<ResolveOutcome>>();
  mocks.deny.mockReturnValue(decision.promise);
  mocks.list.mockResolvedValue(page([ACCESS]));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  const deny = await screen.findByRole("button", {name: "Deny"});
  fireEvent.click(deny); fireEvent.click(deny);
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(mocks.deny).toHaveBeenCalledTimes(1);
  expect(mocks.deny).toHaveBeenCalledWith("workspace", "gate-one", undefined);
  await act(async () => decision.resolve({ok: true, data: {kind: "resolved", data: {
    gate_id: "gate-one", action_id: "publish", outcome: "denied", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "reviewer",
  }}}));
  expect(await screen.findByText(/Request denied/)).toBeTruthy();
  expect(screen.getByText("Denied", {selector:"summary span"})).toBeTruthy();
  expect(screen.getByRole("region", {name: "Approval decision"})).toBeTruthy();
  expect(screen.queryByRole("region", {name: "Needs your approval"})).toBeNull();
  expect(screen.queryByText("1", {selector: "h2 span"})).toBeNull();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  expect(screen.getByTitle("reviewer")).toBeTruthy();
  expect(screen.queryByRole("link")).toBeNull();
});

it("shows a competing approval without reporting that Deny succeeded", async () => {
  mocks.deny.mockResolvedValue({ok: true, data: {kind: "already_resolved", data: {gate_id: "gate-one", action_id: "publish", outcome: "approved", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "reviewer", error_code: "UZ-APPROVAL-006", detail: "Decided elsewhere"}}});
  mocks.list.mockResolvedValue(page([ACCESS]));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Deny"}));
  expect(await screen.findByText(/Request approved/)).toBeTruthy();
  expect(screen.getByRole("region", {name: "Approval decision"})).toBeTruthy();
  expect(mocks.capture).not.toHaveBeenCalled();
});

it("retains an uncertain decision error and permits status review", async () => {
  mocks.approve.mockRejectedValue(new Error("offline"));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  expect(await screen.findAllByText(/decision could not be confirmed/)).not.toHaveLength(0);
  expect(mocks.refresh).not.toHaveBeenCalled();
});

it.each([{}, {kind: "resolved", data: {gate_id: "wrong-gate", outcome: "denied"}}, {kind: "already_resolved", data: {outcome: "pending"}}])("does not confirm a malformed or unrelated decision %#", async data => {
  mocks.approve.mockResolvedValue({ok: true, data});
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  expect(await screen.findAllByText(/decision could not be confirmed/)).not.toHaveLength(0);
  expect(screen.getByRole("button", {name: "Check status"})).toBeTruthy();
  expect(mocks.capture).not.toHaveBeenCalled();
  expect(mocks.refresh).not.toHaveBeenCalled();
});

it("shows the exact evidence with the decision and retains the note after collapsing the row", async () => {
  mocks.list.mockResolvedValue(page([{...ACCESS, detail: "Only the release tag", evidence: {service: "sentry", image: "runner:release"}, expires_at: "2026-11-12T12:00:00Z"}]));
  mocks.approve.mockResolvedValue({ok: false, status: 403, error: "Not permitted", errorCode: "UZ-AUTH-022"});
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  await screen.findByText(ACCESS.proposed_action);
  expect(screen.getByText("Only the release tag")).toBeTruthy();
  expect(screen.getByText(/runner:release/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Reason (optional)"), {target: {value: "  release reviewed  "}});
  fireEvent.click(screen.getByText(ACCESS.proposed_action));
  await waitFor(() => expect(screen.queryByRole("button", {name: "Approve"})).toBeNull());
  await openRequest();
  expect(screen.getByLabelText("Reason (optional)")).toHaveProperty("value", "  release reviewed  ");
  fireEvent.click(screen.getByRole("button", {name: "Approve"}));
  await screen.findByRole("alert");
  expect(mocks.approve).toHaveBeenCalledWith("workspace", "gate-one", "release reviewed");
  expect(screen.queryByText("Request approved.")).toBeNull();
  expect(screen.getByRole("button", {name: "Check status"})).toBeTruthy();
  expect(mocks.capture).not.toHaveBeenCalled();
});

it("shows scope and recorded evidence alongside direct approval", async () => {
  mocks.list.mockResolvedValue(page([{...GATE, detail: "Only the release tag", evidence: {image: "runner:release"}, expires_at: "2026-11-12T12:00:00Z"}]));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  expect(await screen.findByText("Only the release tag")).toBeTruthy();
  expect(screen.getByText(/Deadline/)).toBeTruthy();
  expect(screen.queryByRole("button", {name: "View exact action"})).toBeNull();
  expect(screen.getByText(/runner:release/)).toBeTruthy();
  expect(screen.getByRole("button", {name: "Approve"})).toBeTruthy();
});

it("keeps Approve available after the deadline passes", async () => {
  mocks.list.mockResolvedValue(page([{...GATE, status: "timed_out", expires_at: "2026-11-21T08:00:00Z"}]));
  mocks.approve.mockResolvedValue(receipt("gate-one", "approved"));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest("Deadline passed");
  expect(await screen.findByText("Deadline passed")).toBeTruthy();
  expect(screen.getByRole("button", {name: "Approve"})).toHaveProperty("disabled", false);
  expect(screen.queryByRole("button", {name: "Deny"})).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: "Approve"}));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(mocks.approve).toHaveBeenCalledWith("workspace", "gate-one", undefined);
  expect(screen.queryByText("Deadline passed", {exact:true})).toBeNull();
});

it("says nothing about a deadline while the gate is still pending", async () => {
  render(<FleetApprovalSummary {...PROPS} />);
  await screen.findByText(GATE.proposed_action);
  expect(screen.queryByText("Deadline passed")).toBeNull();
});

it("answers a question in place and never offers approval", async () => {
  mocks.list.mockResolvedValue(page([{...QUESTION, status: "timed_out"}]));
  mocks.answer.mockResolvedValue(receipt("question-one", "answered"));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest("Deadline passed");
  expect(await screen.findByText(QUESTION.proposed_action)).toBeTruthy();
  expect(screen.getByText("Deadline passed")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  const send = screen.getByRole("button", {name: "Send answer"});
  expect(send).toHaveProperty("disabled", true);
  fireEvent.change(screen.getByLabelText("Your answer"), {target: {value: "   "}});
  expect(send).toHaveProperty("disabled", true);
  fireEvent.change(screen.getByLabelText("Your answer"), {target: {value: "  eu-west-1, 東京 after  "}});
  fireEvent.click(send);
  expect(await screen.findByText("Request answered.")).toBeTruthy();
  expect(mocks.answer).toHaveBeenCalledWith("workspace", "question-one", "eu-west-1, 東京 after");
  expect(mocks.approve).not.toHaveBeenCalled();
  expect(mocks.deny).not.toHaveBeenCalled();
});

it("dismisses a question through deny", async () => {
  mocks.list.mockResolvedValue(page([QUESTION]));
  mocks.deny.mockResolvedValue(receipt("question-one", "denied"));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.click(await screen.findByRole("button", {name: "Dismiss"}));
  expect(await screen.findByText("Request denied.")).toBeTruthy();
  expect(mocks.deny).toHaveBeenCalledWith("workspace", "question-one", undefined);
  expect(mocks.answer).not.toHaveBeenCalled();
});

it("keeps the typed answer and shows the refusal when the fleet was archived", async () => {
  mocks.list.mockResolvedValue(page([QUESTION]));
  mocks.answer.mockResolvedValue({ok: false, status: 409, error: "fleet is archived", errorCode: "UZ-AGT-020"});
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  fireEvent.change(await screen.findByLabelText("Your answer"), {target: {value: "Roll back"}});
  fireEvent.click(screen.getByRole("button", {name: "Send answer"}));
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.queryByText("Request answered.")).toBeNull();
  expect(screen.getByLabelText("Your answer")).toHaveProperty("value", "Roll back");
  expect(screen.getByRole("button", {name: "Send answer"})).toHaveProperty("disabled", false);
  expect(mocks.capture).not.toHaveBeenCalled();
});

it("an access card for a host names it and shows only the redirect hostnames", async () => {
  const from = "docs.vendor.example";
  const to = "support.vendor.example";
  const signed = "/private/guide?signature=sensitive";
  mocks.list.mockResolvedValue(page([{...ACCESS, proposed_action: signed, detail: signed, blast_radius: signed,
    evidence: {kind: "host", service: to, scope: null, redirect: {tool: "web_fetch", from_host: from, to_host: to, url: signed}},
    expires_at: "2026-11-12T12:00:00Z"}]));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  expect(await screen.findByText(`Allow this fleet to reach ${to}?`)).toBeTruthy();
  expect(screen.getByText(`received a redirect from ${from} to ${to}.`, {exact: false})).toBeTruthy();
  expect(screen.getByText(/web tools reach .* on future runs until you revoke access/)).toBeTruthy();
  expect(screen.getByText("Respond by", {exact: false})).toBeTruthy();
  expect(screen.getByRole("button", {name: "Deny"})).toBeTruthy();
  expect(document.body.textContent).not.toContain(signed);
  expect(screen.queryByText("Expires", {exact: false})).toBeNull();
});

it.each([
  {from_host: "docs.vendor.example/secret?sig=private", to_host: "support.vendor.example"},
  {from_host: "docs.vendor.example", to_host: "other.example"},
])("withholds approval when redirect evidence cannot be shown safely", async redirect => {
  mocks.list.mockResolvedValue(page([{...ACCESS, evidence: {kind: "host", service: "support.vendor.example",
    redirect: {tool: "web_fetch", ...redirect}}}]));
  render(<FleetApprovalSummary {...PROPS} />);
  expect(await screen.findByText("Request details unavailable.")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  expect(document.body.textContent).not.toContain("sig=private");
});

it("a direct host request can still be approved after its response date", async () => {
  const host = "support.vendor.example";
  mocks.list.mockResolvedValue(page([{...ACCESS, fleet_name: "release-assistant", status: "timed_out",
    evidence: {kind: "host", service: host}, expires_at: "2026-11-12T12:00:00Z"}]));
  mocks.approve.mockResolvedValue(receipt("gate-one", "approved"));
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest("Deadline passed");
  expect(await screen.findByText(`Allow release-assistant to reach ${host}?`)).toBeTruthy();
  expect(screen.queryByText(/received a redirect/)).toBeNull();
  expect(screen.getByText("Respond by", {exact: false})).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Approve"}));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(mocks.approve).toHaveBeenCalledExactlyOnceWith("workspace", "gate-one", undefined);
});
