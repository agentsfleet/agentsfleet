import { cloneElement } from "react";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DurableTaskId } from "@/lib/api/tasks";
import { splitTaskReply, taskQuote } from "@/lib/task-quote";
import { detail, summary } from "../helpers/task-reads";
import { ev, mockStream, postSteerMock, renderThread, threadElement } from "./harness";
import { ACCEPTED, composerInput, operationIdOf, RESEND_LABEL, send } from "./steer-helpers";

const approvals = vi.hoisted(() => ({listApprovalsAction: vi.fn(), answerApprovalAction: vi.fn()}));
vi.mock("@/lib/actions/fleet-approvals", () => approvals);

const task = summary();
const answer = "The release is ready. Run the checks?";
const reply = "Check the redirect first.";
const payload = `> Task: ${task.title} (${task.id})\n\n${reply}`;
const cancel = {name: "Cancel task reply"};

afterEach(() => vi.unstubAllGlobals());

async function openReply() {
  vi.stubGlobal("fetch", async (input: string) => Response.json(String(input).endsWith(task.id)
    ? detail(task) : {items: [task], next_cursor: null}));
  mockStream([{...ev({role: "assistant", actor: "fleet", text: "", reply: answer}),
    durableTaskId: task.id, durableTaskTitle: task.title}]);
  const view = renderThread();
  const row = screen.getByText(answer).closest('[data-role="assistant"]');
  if (!(row instanceof HTMLElement)) throw new Error("Missing task update");
  fireEvent.click(await within(row).findByRole("button", {name: "Reply to task"}));
  return view;
}

it("quotes the task once, restores a refused reply and leaves the next message alone", async () => {
  postSteerMock.mockRejectedValueOnce(new Error("Response lost"))
    .mockResolvedValueOnce(ACCEPTED("confirmed")).mockResolvedValueOnce(ACCEPTED("unrelated"));
  const view = await openReply();
  expect(document.activeElement).toBe(composerInput());
  expect(screen.getByText(`Replying to ${task.title}`)).toBeTruthy();
  await send(reply);
  await waitFor(() => expect(composerInput().value).toBe(reply));
  view.unmount();
  renderThread();
  await waitFor(() => expect(composerInput().value).toBe(reply));
  expect(screen.getByRole("button", cancel)).toBeTruthy();
  await send(reply);
  await waitFor(() => expect(postSteerMock).toHaveBeenCalledTimes(2));
  expect(operationIdOf(1)).toBe(operationIdOf(0));
  expect(screen.queryByRole("button", cancel)).toBeNull();
  await send("Draft release notes.");
  await waitFor(() => expect(postSteerMock.mock.calls.map(call => call[2])).toEqual([payload, payload, "Draft release notes."]));
});

it("keeps a task quote in its own fleet and cancellation preserves the draft", async () => {
  await openReply();
  const addressed = "@other Draft release notes";
  await send(addressed);
  await act(async () => {
    for (const keys of [{}, {ctrlKey: true, shiftKey: true}, {metaKey: true, shiftKey: true}]) {
      fireEvent.keyDown(composerInput(), {key: "Enter", ...keys});
    }
  });
  expect(screen.getByText(/Remove the @address/)).toBeTruthy();
  expect(postSteerMock).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", cancel));
  expect(composerInput().value).toBe(addressed);
  expect(screen.queryByText(/Remove the @address/)).toBeNull();
});

it("renders a saved operator task quote as a label without swallowing ordinary quotes", () => {
  const ordinary = `> Task: check the docs (${task.id.slice(1)})\n\nPlease do.`;
  mockStream([payload, ordinary].map((text, index) => ev({id: String(index), role: "user", actor: "steer:user_abc", text})));
  renderThread();
  const row = screen.getByText(reply).closest('[data-role="user"]');
  if (!(row instanceof HTMLElement)) throw new Error("Missing user message");
  expect(within(row).getByText(task.title)).toBeTruthy();
  expect(row.textContent).not.toContain(task.id);
  expect(screen.getByText(/^Task: check the docs/)).toBeTruthy();
});

it.each(["done", "cancelled"] as const)("blocks retrying a restored reply when newer detail says %s", async status => {
  postSteerMock.mockRejectedValueOnce(new Error("Response lost"));
  const view = await openReply();
  await send(reply);
  await waitFor(() => expect(composerInput().value).toBe(reply));
  view.unmount();
  const terminal = {...summary(task.id, status, 2), title: "Final task title"};
  vi.stubGlobal("fetch", async (input: string) => Response.json(String(input).endsWith(task.id)
    ? detail(terminal) : {items: [task], next_cursor: null}));
  renderThread();
  await screen.findAllByText(terminal.title);
  await screen.findByText(/This task is unavailable/);
  expect(screen.queryByRole("button", {name: "Reply to task"})).toBeNull();
  const resend = screen.getByRole("button", {name: RESEND_LABEL});
  expect(resend.hasAttribute("disabled")).toBe(true);
  fireEvent.click(resend);
  expect(postSteerMock).toHaveBeenCalledTimes(1);
  expect(composerInput().value).toBe(reply);
});

it("keeps an unrelated draft separate when the task send is refused late", async () => {
  const pending = Promise.withResolvers<never>();
  postSteerMock.mockReturnValueOnce(pending.promise);
  await openReply();
  await send(reply);
  await waitFor(() => expect(postSteerMock).toHaveBeenCalledTimes(1));
  const unrelated = "Write release notes.";
  fireEvent.change(composerInput(), {target: {value: unrelated}});
  await act(async () => pending.reject(new Error("Lost response")));
  expect(composerInput().value).toBe(unrelated);
  expect(screen.queryByRole("button", cancel)).toBeNull();
  expect(screen.getByRole("button", {name: RESEND_LABEL})).toBeTruthy();
});

it("keeps a one-line quote for file-only replies and normalizes a multiline task name", () => {
  const quote = taskQuote({id: DurableTaskId.parse(task.id), title: "  Launch   🚀\n  (phase 2) "});
  const stored = `> ${quote.text}`;
  expect(splitTaskReply(stored, true)).toEqual({id: task.id, title: "Launch 🚀 (phase 2)", text: ""});
  expect(splitTaskReply(stored)).toBeUndefined();
});

it("protects a task draft when a fleet question arrives", async () => {
  const view = await openReply();
  const draft = "Hold the merge";
  fireEvent.change(composerInput(), {target: {value: draft}});
  const thread = threadElement();
  const gate = {gate_id: "question", action_id: "ask", workspace_id: thread.props.workspaceId, fleet_id: thread.props.fleetId,
    status: "pending", gate_type: "question", proposed_action: "Which color?", tool_name: "ask_user", action_name: "ask", blast_radius: ""};
  approvals.listApprovalsAction.mockResolvedValue({ok: true, data: {items: [gate], next_cursor: null}});
  view.rerender(cloneElement(thread, {approvals: {count: 1, href: "#fleet-approvals"}}));
  const input = await screen.findByRole("textbox", {name: "Reply to the fleet’s question…"});
  expect(screen.getAllByRole("button", {name: "Summary"}).some(button => button.getAttribute("aria-description") === "Question waiting for your reply")).toBe(true);
  expect(screen.getByText("Cancel the task reply to answer the fleet’s question.")).toBeTruthy();
  expect(screen.getByRole("button", {name: "Send"}).hasAttribute("disabled")).toBe(true);
  fireEvent.keyDown(input, {key: "Enter"});
  expect(approvals.answerApprovalAction).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Cancel task reply"}));
  expect(document.activeElement).toBe(input);
  expect(input instanceof HTMLTextAreaElement && input.value).toBe(draft);
});
