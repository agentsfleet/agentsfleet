import type { ActionResult } from "@/lib/actions/with-token";
import type { ResolveOutcome } from "@/lib/api/approvals";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { APPROVAL_DECISION } from "@/lib/api/approvals-types";
import { useApprovalDecision } from "./use-approval-decision";

const mocks = vi.hoisted(() => ({approve: vi.fn(), deny: vi.fn(), answer: vi.fn(), capture: vi.fn()}));
vi.mock("@/lib/actions/fleet-approvals", () => ({approveApprovalAction: mocks.approve, denyApprovalAction: mocks.deny, answerApprovalAction: mocks.answer}));
vi.mock("@/lib/analytics/posthog", () => ({captureProductEvent: mocks.capture}));
const IDENTITY = {workspace_id: "workspace", fleet_id: "fleet", gate_id: "gate"};
const OUTCOME: ResolveOutcome = {kind: "resolved", data: {
  gate_id: "gate", action_id: "publish", outcome: "denied", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "reviewer",
}};

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

it("submits one decision while pending and allows retry after an explicit refusal", async () => {
  const request = Promise.withResolvers<ActionResult<ResolveOutcome>>();
  mocks.deny.mockReturnValueOnce(request.promise).mockResolvedValueOnce({ok: true, data: OUTCOME});
  const onResolved = vi.fn();
  const {result} = renderHook(() => useApprovalDecision(IDENTITY, onResolved));
  let submitted: ReturnType<typeof result.current.resolve> | undefined;
  act(() => {submitted = result.current.resolve(APPROVAL_DECISION.DENY, "  Incorrect image  ");});
  await act(() => result.current.resolve(APPROVAL_DECISION.APPROVE));
  expect(result.current.pending).toBe(true);
  expect(mocks.deny).toHaveBeenCalledWith("workspace", "gate", "Incorrect image");
  expect(mocks.approve).not.toHaveBeenCalled();
  await act(async () => {request.resolve({ok: false, status: 403, error: "Not allowed"}); await submitted;});
  expect(result.current.pending).toBe(false);
  expect(result.current.error).toBeTruthy();
  expect(onResolved).not.toHaveBeenCalled();
  await act(() => result.current.resolve(APPROVAL_DECISION.DENY));
  expect(onResolved).toHaveBeenCalledWith(OUTCOME.data);
  expect(result.current.error).toBeNull();
  expect(mocks.deny).toHaveBeenCalledTimes(2);
});

it.each(["fulfilled", "rejected"])("ignores a %s decision response after its scope unmounts", async completion => {
  const request = Promise.withResolvers<ActionResult<ResolveOutcome>>();
  mocks.deny.mockReturnValue(request.promise);
  const onResolved = vi.fn();
  const {result, unmount} = renderHook(() => useApprovalDecision(IDENTITY, onResolved));
  let submitted: ReturnType<typeof result.current.resolve> | undefined;
  act(() => {submitted = result.current.resolve(APPROVAL_DECISION.DENY);});
  unmount();
  await act(async () => {
    if (completion === "fulfilled") request.resolve({ok: true, data: OUTCOME});
    else request.reject(new Error("Response lost"));
    await submitted;
  });
  expect(onResolved).not.toHaveBeenCalled();
  expect(mocks.capture).not.toHaveBeenCalled();
});

it("sends a question's trimmed answer and records no reason for it", async () => {
  const answered: ResolveOutcome = {kind: "resolved", data: {...OUTCOME.data, outcome: "answered"}};
  mocks.answer.mockResolvedValue({ok: true, data: answered});
  const onResolved = vi.fn();
  const {result} = renderHook(() => useApprovalDecision(IDENTITY, onResolved));
  await act(() => result.current.resolve(APPROVAL_DECISION.ANSWER, "  Rotate the key first  "));
  expect(mocks.answer).toHaveBeenCalledWith("workspace", "gate", "Rotate the key first");
  expect(mocks.approve).not.toHaveBeenCalled();
  expect(mocks.deny).not.toHaveBeenCalled();
  expect(mocks.capture).toHaveBeenCalledWith("approval_resolved", {gate_id: "gate", decision: "answer", has_reason: false});
  expect(onResolved).toHaveBeenCalledWith(answered.data);
});

it("refuses to confirm an answer the daemon recorded as a denial", async () => {
  mocks.answer.mockResolvedValue({ok: true, data: OUTCOME});
  const onResolved = vi.fn();
  const {result} = renderHook(() => useApprovalDecision(IDENTITY, onResolved));
  await act(() => result.current.resolve(APPROVAL_DECISION.ANSWER, "Yes"));
  expect(result.current.error).toMatch(/could not be confirmed/);
  expect(onResolved).not.toHaveBeenCalled();
  expect(mocks.capture).not.toHaveBeenCalled();
});

it.each([undefined, 408, 502])("requires a read before resubmitting after an unconfirmed %s response", async status => {
  mocks.deny.mockResolvedValue({ok: false, status, error: "No receipt"});
  const onResolved = vi.fn();
  const {result} = renderHook(() => useApprovalDecision(IDENTITY, onResolved));
  await act(() => result.current.resolve(APPROVAL_DECISION.DENY));
  await act(() => result.current.resolve(APPROVAL_DECISION.DENY));
  expect(mocks.deny).toHaveBeenCalledTimes(1);
  expect(result.current.locked).toBe(true);
  expect(onResolved).not.toHaveBeenCalled();
});

it.each(["publish", "unexpected"])("compares a decision receipt against the listed action (%s)", async action_id => {
  mocks.deny.mockResolvedValue({ok: true, data: OUTCOME});
  const onResolved = vi.fn();
  const {result} = renderHook(() => useApprovalDecision({...IDENTITY, action_id}, onResolved));
  await act(() => result.current.resolve(APPROVAL_DECISION.DENY));
  expect(onResolved).toHaveBeenCalledTimes(action_id === "publish" ? 1 : 0);
  expect(result.current.locked).toBe(action_id !== "publish");
});
