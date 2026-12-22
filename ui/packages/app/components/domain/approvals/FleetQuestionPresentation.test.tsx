import { AssistantRuntimeProvider, ThreadPrimitive, useExternalStoreRuntime, type ThreadMessageLike } from "@assistant-ui/react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { GATE, PROPS, mocks, page } from "@/tests/helpers/fleet-approval-fixtures";
import { renderFleetMessage } from "../activity/messages/fleetMessageRenderers";
import { FleetApprovalSummary } from "./FleetApprovalSummary";
import { FleetQuestionPresentation, usePendingFleetRequest } from "./FleetQuestionPresentation";

const PROMPT = "Keep the colon in the title?";
const QUESTION = {...GATE, gate_type: "question", proposed_action: PROMPT};
const ASK = {type: "tool-call", toolCallId: "ask-1", toolName: "ask_user", args: {question: PROMPT}} as const;
const reply = (id: string, text: string): ThreadMessageLike => ({id, role: "assistant",
  content: [ASK, {type: "text", text}], status: {type: "complete", reason: "stop"}});
const HISTORY = [reply("asking:reply", PROMPT)];

function Chat({messages = HISTORY, revision = 1, count = PROPS.count}: {messages?: ThreadMessageLike[]; revision?: number; count?: number}) {
  const runtime = useExternalStoreRuntime({messages, isRunning: false, convertMessage: (message: ThreadMessageLike) => message, onNew: async () => {}});
  return <AssistantRuntimeProvider runtime={runtime}><FleetQuestionPresentation>
    <ThreadPrimitive.Messages>{renderFleetMessage}</ThreadPrimitive.Messages>
    <FleetApprovalSummary {...PROPS} inline revision={revision} count={count} />
    <PendingIndicator count={count} />
  </FleetQuestionPresentation></AssistantRuntimeProvider>;
}

function PendingIndicator({count}: {count: number}) {
  return usePendingFleetRequest(count) ? <output>Request pending</output> : null;
}

it("keeps a second confirmed request pending while the first decision receipt stays open", async () => {
  mocks.list.mockResolvedValue(page());
  mocks.approve.mockResolvedValue({ok: true, data: {kind: "resolved", data: {
    gate_id: GATE.gate_id, action_id: "publish", outcome: "approved", resolved_at: "2026-12-07T10:00:00Z", resolved_by: "operator",
  }}});
  const view = render(<Chat messages={[]} count={0} />);
  fireEvent.click(await screen.findByRole("button", {name: "Approve"}));
  const receipt = await screen.findByRole("button", {name: "Check remaining requests"});
  expect(screen.queryByText("Request pending")).toBeNull();

  const next = Promise.withResolvers();
  mocks.list.mockReturnValue(next.promise);
  view.rerender(<Chat messages={[]} count={0} revision={2} />);
  await act(async () => next.resolve(page([{...GATE, gate_id: "gate-two", proposed_action: "Publish release notes"}])));
  expect(receipt).toBe(screen.getByRole("button", {name: "Check remaining requests"}));
  expect(screen.getByText("Request pending")).toBeTruthy();
});

it("shows one actionable question, keeps its tools and restores the reply when its gate closes", async () => {
  mocks.list.mockResolvedValueOnce(page([QUESTION])).mockResolvedValueOnce(page([]));
  const view = render(<Chat />);
  const gate = await screen.findByRole("region", {name: "Question for you"});
  expect(within(gate).getByText(PROMPT)).toBeTruthy();
  expect(within(gate).getByRole("heading", {name: "Question for you"}).classList.contains("text-warning")).toBe(false);
  expect(screen.getAllByText(PROMPT)).toHaveLength(1);
  expect(screen.getByRole("button", {name: /^Tool activity:/})).toBeTruthy();
  view.rerender(<Chat revision={2} />);
  await waitFor(() => expect(screen.queryByRole("region", {name: "Question for you"})).toBeNull());
  expect(await screen.findByText(PROMPT)).toBeTruthy();
});

it("links a historical gate receipt to the authenticated current request only while it is available", async () => {
  mocks.list.mockResolvedValueOnce(page([QUESTION])).mockResolvedValueOnce(page([]));
  const history: ThreadMessageLike[] = [{id: "earlier-request", role: "system", content: "A different request",
    metadata: {custom: {actor: "gate_blocked", status: "gate_blocked"}}}];
  const view = render(<Chat messages={history} />);
  const link = await screen.findByRole("link", {name: "View current request"});
  expect(link.getAttribute("href")).toBe("#fleet-approvals");
  expect(document.getElementById("fleet-approvals")?.textContent).toContain(PROMPT);
  view.rerender(<Chat messages={history} revision={2} />);
  await waitFor(() => expect(screen.queryByRole("link", {name: "View current request"})).toBeNull());
  expect(screen.getByText("A different request")).toBeTruthy();
});

it("keeps earlier questions, other replies and unverified matches in history", async () => {
  mocks.list.mockResolvedValue(page([QUESTION]));
  const earlier = reply("original:reply", PROMPT);
  const user: ThreadMessageLike = {id: "steer", role: "user", content: "Try another title."};
  const view = render(<Chat messages={[earlier, user, reply("different:reply", "Keep the hyphen?")]} />);
  await screen.findByRole("region", {name: "Question for you"});
  expect(screen.getAllByText(PROMPT)).toHaveLength(2);
  expect(screen.getByText("Keep the hyphen?")).toBeTruthy();
  view.rerender(<Chat messages={[earlier, user, reply("latest:reply", PROMPT)]} />);
  expect(screen.getAllByText(PROMPT)).toHaveLength(2);
  view.rerender(<Chat messages={[earlier, user]} />);
  expect(screen.getAllByText(PROMPT)).toHaveLength(2);
  view.rerender(<Chat messages={[{id: "ordinary:reply", role: "assistant", content: PROMPT}]} />);
  expect(screen.getAllByText(PROMPT)).toHaveLength(2);
  view.rerender(<Chat messages={[]} />);
  expect(screen.getAllByText(PROMPT)).toHaveLength(1);
  view.rerender(<Chat messages={[{id: "two:reply", role: "assistant", content: [ASK, {type: "text", text: "Consider both."}, {type: "text", text: PROMPT}]}]} />);
  expect(screen.getByText("Consider both.")).toBeTruthy();
  expect(screen.getAllByText(PROMPT)).toHaveLength(2);
});

it("preserves all choices, including a different final option, in a multiline question", async () => {
  const choices = PROMPT + "\n\n1. Research: notes\n2. Research notes";
  const different = PROMPT + "\n\n1. Research: notes\n2. Research Notes";
  mocks.list.mockResolvedValue(page([{...QUESTION, proposed_action: choices}]));
  const view = render(<Chat messages={[reply("multiline:reply", choices)]} />);
  const gate = await screen.findByRole("region", {name: "Question for you"});
  expect(gate.querySelector("p")?.textContent).toBe(PROMPT);
  expect(within(gate).getAllByRole("listitem").map(row => row.textContent)).toEqual(["Research: notes", "Research notes"]);
  expect(screen.getAllByText("Research: notes", {exact: true})).toHaveLength(1);
  view.rerender(<Chat messages={[reply("multiline:reply", different)]} />);
  expect(screen.getByText("Research Notes", {exact: true})).toBeTruthy();
  expect(gate.querySelector("p")?.textContent).toBe(PROMPT);
  expect(within(gate).getAllByRole("listitem").map(row => row.textContent)).toEqual(["Research: notes", "Research notes"]);
});

it("restores the recorded assistant text on loss of gate access", async () => {
  mocks.list.mockResolvedValueOnce(page([QUESTION])).mockResolvedValueOnce({ok: false, status: 403});
  const view = render(<Chat />);
  await screen.findByRole("region", {name: "Question for you"});
  view.rerender(<Chat revision={2} />);
  await screen.findByText("Request details unavailable.");
  expect(screen.queryByRole("region", {name: "Question for you"})).toBeNull();
  expect(screen.getAllByText(PROMPT)).toHaveLength(1);
});
