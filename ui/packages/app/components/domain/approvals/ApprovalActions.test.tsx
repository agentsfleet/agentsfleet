import type { ResolveOutcome } from "@/lib/api/approvals";
import type { ActionResult } from "@/lib/actions/with-token";
import type { AppendMessage } from "@assistant-ui/react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ACCESS, GATE, PROPS, mocks, openRequest, page } from "@/tests/helpers/fleet-approval-fixtures";
import { AccessReview } from "./ApprovalActions";
import { FleetApprovalSummary } from "./FleetApprovalSummary";
import type { BindFleetQuestion } from "./FleetQuestion";

const QUESTION = {...GATE, gate_id: "question-one", gate_type: "question", proposed_action: "Which region should the rollback target?",
  tool_name: "ask_user", action_name: "ask", blast_radius: ""};
const receipt = (gate_id: string, outcome: string) => ({ok: true, data: {kind: "resolved", data: {
  gate_id, action_id: "ask", outcome, resolved_at: "2026-11-21T10:00:00Z", resolved_by: "reviewer"}}});

it.each([
  {gate_id: "other"}, {workspace_id: "other"}, {fleet_id: "other"},
  {gate_type: "question"}, {status: "approved"},
])("withholds access decisions for a mismatched or closed request %j", async mismatch => {
  mocks.read.mockResolvedValue({ok: true, data: {...ACCESS, ...mismatch}});
  render(<AccessReview workspace={PROPS.workspaceId} fleet={PROPS.fleetId} gateId={ACCESS.gate_id} close={vi.fn()} reload={vi.fn()} />);
  expect(await screen.findByText(/could not be verified/)).toBeTruthy();
  expect(screen.queryByRole("button", {name: /^(Approve|Deny)$/})).toBeNull();
  expect(mocks.read).toHaveBeenCalledExactlyOnceWith(PROPS.workspaceId, ACCESS.gate_id);
});

it("approving an access card sends one approve", async () => {
  mocks.list.mockResolvedValue(page([ACCESS]));
  mocks.approve.mockResolvedValue({ok: false, status: 403, error: "Only a signed-in person can approve access.", errorCode: "UZ-AUTH-001"});
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  const approve = await screen.findByRole("button", {name: "Approve"});
  expect(screen.getByRole("button", {name: "Deny"})).toBeTruthy();
  expect(screen.getByText("Restore sentry access?")).toBeTruthy();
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

it("shows the exact evidence with the decision without an optional reason input", async () => {
  mocks.list.mockResolvedValue(page([{...ACCESS, detail: "Only the release tag", evidence: {service: "sentry", image: "runner:release"}, expires_at: "2026-11-12T12:00:00Z"}]));
  mocks.approve.mockResolvedValue({ok: false, status: 403, error: "Not permitted", errorCode: "UZ-AUTH-022"});
  render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  await screen.findByText("Restore sentry access?");
  expect(screen.getByText("Only the release tag")).toBeTruthy();
  expect(screen.queryByText(/runner:release/)).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: "Request details"}));
  expect(await screen.findByText(/runner:release/)).toBeTruthy();
  expect(screen.queryByLabelText("Reason (optional)")).toBeNull();
  fireEvent.click(screen.getByText("Restore sentry access?"));
  await waitFor(() => expect(screen.queryByRole("button", {name: "Approve"})).toBeNull());
  await openRequest();
  fireEvent.click(screen.getByRole("button", {name: "Approve"}));
  await screen.findByRole("alert");
  expect(mocks.approve).toHaveBeenCalledWith("workspace", "gate-one", undefined);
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

it("shows the question without approval or separate answer controls", async () => {
  mocks.list.mockResolvedValue(page([{...QUESTION, status: "timed_out"}]));
  render(<FleetApprovalSummary {...PROPS} />);
  expect(await screen.findByText(QUESTION.proposed_action)).toBeTruthy();
  expect(screen.getByText("Question expired — reply to continue")).toBeTruthy();
  expect(screen.getByRole("region", {name: "Question for you"})).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.queryByRole("button", {name: "Dismiss"})).toBeNull();
});

it.each([
  [1, null], [2, "1 more request is waiting. It opens once you answer this one."],
  [3, "2 more requests are waiting. The next one opens once you answer this one."],
] as const)("says how many requests wait behind a question when %s are pending", async (count, note) => {
  mocks.list.mockResolvedValue(page([QUESTION]));
  render(<FleetApprovalSummary {...PROPS} inline count={count} />);
  await screen.findByText(QUESTION.proposed_action);
  expect(screen.queryByText(/waiting/)?.textContent ?? null).toBe(note);
});

it("lets an expired question focus the existing composer without sending or replacing its draft", async () => {
  mocks.list.mockResolvedValue(page([{...QUESTION, status: "timed_out", proposed_action: "Rollback to *which* `region`?"}]));
  const bind = vi.fn<BindFleetQuestion>();
  render(<div data-aui-thread-root="">
    <FleetApprovalSummary {...PROPS} inline bindQuestion={bind} />
    <div data-aui-composer-type="thread"><textarea aria-label="Draft" defaultValue="eu-west" /></div>
  </div>);
  fireEvent.click(await screen.findByRole("button", {name: "Reply in chat"}));
  expect(screen.getByText("region").tagName).toBe("CODE");
  expect(screen.getByText("which").tagName).toBe("EM");
  expect(document.activeElement).toBe(screen.getByRole("textbox", {name: "Draft"}));
  expect(document.activeElement).toHaveProperty("value", "eu-west");
  expect(mocks.answer).not.toHaveBeenCalled();
});

it("rejects attachments, checks an uncertain answer, and unregisters the question on unmount", async () => {
  mocks.list.mockResolvedValue(page([QUESTION]));
  mocks.answer.mockResolvedValue({ok: false, status: 504, error: "Connection lost"});
  mocks.check.mockResolvedValue({ok: true, data: {kind: "open", status: "pending"}});
  const bind = vi.fn<BindFleetQuestion>();
  const view = render(<FleetApprovalSummary {...PROPS} bindQuestion={bind} />);
  await screen.findByText(QUESTION.proposed_action);
  const submit = bind.mock.calls[0]![0]!;
  const answer: AppendMessage = {role: "user", content: [{type: "text", text: "Blue"}], createdAt: new Date(0),
    metadata: {custom: {}}, parentId: null, sourceId: null, runConfig: undefined};
  await act(async () => {
    await expect(submit({...answer, content: []})).rejects.toThrow();
    await expect(submit({...answer, content: [...answer.content, {type: "image", image: "demo.png"}]})).rejects.toThrow();
  });
  expect((await screen.findByRole("alert")).textContent).toContain("Reply with text");
  expect(mocks.answer).not.toHaveBeenCalled();
  await act(async () => {await expect(submit(answer)).rejects.toThrow();});
  fireEvent.click(await screen.findByRole("button", {name: "Check status"}));
  await waitFor(() => expect(mocks.check).toHaveBeenCalled());
  view.unmount();
  expect(bind).toHaveBeenLastCalledWith(null);
  await expect(submit(answer)).rejects.toThrow();
});

it("omits blast radius text when an access request leaves it blank", async () => {
  mocks.list.mockResolvedValue(page([{...ACCESS, blast_radius: ""}]));
  const {container} = render(<FleetApprovalSummary {...PROPS} />);
  await openRequest();
  expect(screen.getByRole("button", {name: "Approve"})).toBeTruthy();
  expect(Array.from(container.querySelectorAll("p"), node => node.textContent)).toEqual([
    "Future runs of this fleet can use this resource again.",
  ]);
});

it("reads and decides the selected access request from the review dialog", async () => {
  const reload = vi.fn();
  const close = vi.fn();
  const pending = Promise.withResolvers<unknown>();
  mocks.read.mockReturnValue(pending.promise);
  mocks.approve.mockResolvedValue(receipt(ACCESS.gate_id, "approved"));
  render(<AccessReview workspace={PROPS.workspaceId} fleet={PROPS.fleetId} gateId={ACCESS.gate_id} close={close} reload={reload} />);
  expect(screen.getByText("Reading request…")).toBeTruthy();
  await act(async () => pending.resolve({ok: true, data: ACCESS}));
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  expect(await screen.findByText("Request approved.")).toBeTruthy();
  expect(reload).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", {name: "Check remaining requests"}));
  expect(close).toHaveBeenCalledOnce();
});

it.each(["refused", "interrupted"] as const)("refreshes access after a %s request read", async cause => {
  if (cause === "refused") mocks.read.mockResolvedValue({ok: false, error: "Forbidden"});
  else mocks.read.mockRejectedValue(new Error("offline"));
  const reload = vi.fn();
  const close = vi.fn();
  render(<AccessReview workspace={PROPS.workspaceId} fleet={PROPS.fleetId} gateId={ACCESS.gate_id} close={close} reload={reload} />);
  fireEvent.click(await screen.findByRole("button", {name: "Refresh access"}));
  expect(reload).toHaveBeenCalledOnce();
  expect(close).toHaveBeenCalledOnce();
});

it.each([true, false])("ignores a discarded review read even if it completes (ok=%s)", async ok => {
  const pending = Promise.withResolvers<unknown>();
  mocks.read.mockReturnValue(pending.promise);
  const view = render(<AccessReview workspace={PROPS.workspaceId} fleet={PROPS.fleetId} gateId={ACCESS.gate_id} close={vi.fn()} reload={vi.fn()} />);
  view.unmount();
  await act(async () => {
    if (ok) pending.resolve({ok, data: ACCESS});
    else pending.reject(new Error("offline"));
  });
  expect(screen.queryByRole("dialog")).toBeNull();
});
