import { ev, mockStream, renderThread, threadElement } from "./harness";
import { expect, it } from "vitest";
import { fireEvent, screen, within } from "@testing-library/react";
import { CONTEXT_STATE } from "@/lib/context-progress";
import { replyThinking } from "@/components/domain/activity/replies/fleet-reply-content";

const start = {generation: 1, state: CONTEXT_STATE.summarizing};
const end = {generation: 1, state: CONTEXT_STATE.resuming};
const TOOL_STARTED_AT_MS = 1_000;
function turn() { return ev({id: "summarizing-run", actor: "operator", role: "user", text: "Continue the investigation", status: "received"}); }

it("announces context compaction once beside tools and a partial answer, then removes it on settlement", () => {
  const running = {...turn(), reply: "Original partial answer", contextProgress: start,
    tools: [{name: "read_file", startedAtMs: TOOL_STARTED_AT_MS, ms: 10, done: true}]};
  mockStream([running]);
  const view = renderThread();
  const chat = within(screen.getByRole("log", {name: "Chat"}));
  const cue = chat.getByText("Compacting conversation context");
  expect(cue.closest("output")?.getAttribute("aria-live")).toBe("polite");
  expect(screen.getAllByText("Compacting conversation context")).toEqual([cue]);
  mockStream([{...running, contextProgress: {...start, generation: 2}}]);
  view.rerender(threadElement());
  expect(chat.getByText("Compacting conversation context")).toBe(cue);
  expect(screen.getByText("Original partial answer")).toBeTruthy();
  expect(chat.queryByLabelText("streaming")).toBeNull();
  expect(view.container.querySelector(".fleet-arriving-text")).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/}));
  expect(screen.getByRole("list", {name: "Tool activity"})).toBeTruthy();
  mockStream([{...running, contextProgress: {...end, generation: 2}}]);
  view.rerender(threadElement());
  expect(chat.getByText("Continuing…")).toBe(cue);
  expect(chat.queryByLabelText("streaming")).toBeNull();
  mockStream([{...running, contextProgressHidden: true, reply: "New evidence"}]);
  view.rerender(threadElement());
  expect(chat.getByLabelText("streaming")).toBeTruthy();
  mockStream([{...running, status: "processed", reply: "Durable final answer"}]);
  view.rerender(threadElement());
  expect(screen.getByText("Durable final answer")).toBeTruthy();
  expect(screen.queryByText("Compacting conversation context")).toBeNull();
  expect(screen.queryByText("Continuing…")).toBeNull();
});

it("replaces the empty working indicator with one summary announcement", () => {
  mockStream([{...turn(), contextProgress: start}]);
  renderThread();
  const rows = document.querySelectorAll<HTMLElement>('[data-role="assistant"]');
  const reply = rows.item(rows.length - 1);
  expect(within(reply).getAllByRole("status")).toHaveLength(1);
  expect(within(reply).getByRole("status").textContent).toContain("Compacting conversation context");
  expect(within(reply).queryByRole("status", {name: "Working"})).toBeNull();
});

it("does not treat a recorded reasoning span with no stream status as live", () => {
  expect(replyThinking([{type: "reasoning", text: "Earlier observation"}])).toBe(false);
});

it("hides a recovered status hint and keeps the ordinary working indicator", () => {
  mockStream([{...turn(), contextProgress: start, contextProgressHidden: true}]);
  renderThread();
  expect(screen.queryByText("Compacting conversation context")).toBeNull();
  expect(screen.getByRole("status", {name: "Working"})).toBeTruthy();
});
