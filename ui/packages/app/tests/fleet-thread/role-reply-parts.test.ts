import { ev, mockStream, renderThread, threadElement, ZID } from "./harness";
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { streams, streamWrapper } from "@/tests/helpers/fleet-streams";
import { OUTCOME } from "@/lib/turns/turn-summary";
import { REPLY_ACTIONS_TEST_ID } from "@/components/domain/activity/replies/FleetReplyActions";

// The reply as assistant-ui message parts, rendered through the real runtime:
// the operator's turn splits into its trigger and a reply message whose status
// and parts drive every state below.

const COMPOSER_NAME = "Message your fleet…";
const TOOL_CALLS = "Tool activity";
const COPY_REPLY = "Copy reply";
const QUOTE_REPLY = "Quote reply";
const TOOL_STARTED_AT_MS = 1_000;
const TOOL_WALL_MS = 700;

function replyRow(): HTMLElement {
  const rows = document.querySelectorAll<HTMLElement>('[data-role="assistant"]');
  const row = rows[rows.length - 1];
  if (row === undefined) throw new Error("no reply row rendered");
  return row;
}

function messageRoot(of: HTMLElement): HTMLElement {
  const root = of.closest<HTMLElement>('[data-testid="fleet-message"]');
  if (root === null) throw new Error("row outside a message root");
  return root;
}

describe("FleetThread — reply parts", () => {
  it("test_inflight_turn_has_running_reply", () => {
    mockStream([ev({ id: "optim-1", role: "user", actor: "steer:pending", text: "deploy the canary", status: "optimistic", clientTimestamp: true })]);
    renderThread();
    expect(screen.getByText("deploy the canary")).toBeTruthy();
    // The reply row exists before any word, holding only the wait state.
    const reply = replyRow();
    expect(within(reply).getByRole("status", { name: "Sending…" })).toBeTruthy();
    expect(within(reply).queryByRole("list", { name: TOOL_CALLS })).toBeNull();
    expect(within(reply).queryByRole("button")).toBeNull();
    // A running reply marks the thread running, and the composer still steers.
    const composer = screen.getByRole("textbox", { name: COMPOSER_NAME }) as HTMLTextAreaElement;
    expect(composer.disabled).toBe(false);
    fireEvent.change(composer, { target: { value: "and roll back" } });
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("test_reply_renders_through_grouped_parts", () => {
    mockStream([ev({
      role: "user", actor: "operator", text: "Review it", status: "processed",
      reasoning: "Weighing the blast radius.", reply: "Opened the PR.",
      tools: [{ name: "search_repo", startedAtMs: TOOL_STARTED_AT_MS, ms: TOOL_WALL_MS, done: true }],
    })]);
    renderThread();
    const reply = replyRow();
    const chip = within(reply).getByRole("button", { name: /^Thought/ });
    expect(messageRoot(reply).getAttribute("data-skip-layout")).toBe("true");
    fireEvent.click(within(reply).getByRole("button", { name: /^Tool activity:/ }));
    const tools = within(reply).getByRole("list", { name: TOOL_CALLS });
    const answer = within(reply).getByText("Opened the PR.");
    fireEvent.click(within(tools).getByRole("button", {name: /using search_repo/i}));
    expect(within(tools).getByText("Action · search_repo")).toBeTruthy();
    // Reasoning, then tools, then the answer — the library's grouping order.
    expect(chip.compareDocumentPosition(tools) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(tools.compareDocumentPosition(answer) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("reports the committed Markdown for its own turn and skips unchanged or settled text", () => {
    const seen: (string | null | undefined)[] = [];
    const report = vi.spyOn(streams, "answerRendered").mockImplementation(() => {
      seen.push(document.querySelector(".fleet-markdown strong")?.textContent);
    });
    const thread = (reply: string, status: "received" | "processed" = "received") => {
      mockStream([ev({id: "evt_live", role: "user", actor: "operator", text: "Go", status, reply})]);
      return threadElement();
    };
    const view = render(thread("**One**"), {wrapper: streamWrapper});
    view.rerender(thread("**One**"));
    view.rerender(thread("**One more**"));
    expect(report).toHaveBeenLastCalledWith(ZID, "evt_live", "**One more**".length);
    view.rerender(thread("**Saved**", "processed"));
    report.mockRestore();
    expect(seen).toEqual(["One", "One more"]);
    expect(screen.getByText("Saved")).toBeTruthy();
  });

  it("test_text_part_and_settled_row", () => {
    const streaming = ev({ id: "evt_stream", role: "user", actor: "operator", text: "Go", status: "received", reply: "Half an answer" });
    mockStream([streaming]);
    const view = renderThread();
    expect(within(replyRow()).getByText("Writing…").getAttribute("data-chat-loading")).toBe("true");
    expect(within(replyRow()).getByLabelText("streaming").className).toContain("sr-only");
    expect(within(replyRow()).queryByRole("button", { name: COPY_REPLY })).toBeNull();
    expect(messageRoot(replyRow()).getAttribute("data-settled")).toBeNull();
    expect(messageRoot(replyRow()).getAttribute("data-skip-layout")).toBeNull();

    mockStream([{ ...streaming, status: "processed", reply: "The whole answer" }]);
    view.rerender(threadElement());
    expect(within(replyRow()).getByText("The whole answer")).toBeTruthy();
    expect(within(replyRow()).queryByLabelText("streaming")).toBeNull();
    expect(within(replyRow()).queryByText("Writing…")).toBeNull();
    expect(within(replyRow()).getByRole("button", { name: COPY_REPLY })).toBeTruthy();
    expect(messageRoot(replyRow()).getAttribute("data-settled")).toBe("true");
    expect(messageRoot(replyRow()).getAttribute("data-skip-layout")).toBeNull();
    // The operator's row is always laid out: the viewport's top anchor pins it
    // by its height, and a skipped row would report a stand-in height.
    expect(messageRoot(screen.getByText("Go")).getAttribute("data-settled")).toBeNull();
  });

  it("should reserve the action bar's height while streaming and fill that same slot when the reply settles", () => {
    const streaming = ev({ id: "evt_reserve", role: "user", actor: "operator", text: "Go", status: "received", reply: "Half an answer" });
    mockStream([streaming]);
    const view = renderThread();
    const slot = within(replyRow()).queryByTestId(REPLY_ACTIONS_TEST_ID);
    // The slot holds its full height before the answer is final, with nothing
    // inside it to focus or announce.
    expect(slot?.className ?? "").toMatch(/\bh-11\b/);
    expect(slot?.childElementCount).toBe(0);
    expect(slot?.textContent).toBe("");

    mockStream([{ ...streaming, status: "processed", reply: "The whole answer" }]);
    view.rerender(threadElement());
    const settled = within(replyRow()).getByTestId(REPLY_ACTIONS_TEST_ID);
    // The same node, so settling adds controls without mounting new height.
    expect(settled).toBe(slot);
    expect(settled.className).toMatch(/\bh-11\b/);
    expect(within(settled).getByRole("button", { name: COPY_REPLY })).toBeTruthy();
    expect(within(settled).getByRole("button", { name: QUOTE_REPLY })).toBeTruthy();
  });

  it("test_outcome_floor_without_text_part", () => {
    mockStream([ev({ role: "user", actor: "operator", text: "Anything?", status: "processed", outcome: OUTCOME.COMPLETED })]);
    const view = renderThread();
    expect(within(replyRow()).getByText(OUTCOME.COMPLETED)).toBeTruthy();
    expect(replyRow().getAttribute("data-failed")).toBeNull();
    expect(replyRow().querySelector("[data-failed-outcome]")).toBeNull();
    // The dashboard's own sentence reads as a system line, not as the fleet's words.
    expect(within(replyRow()).getByText(OUTCOME.COMPLETED).className).toMatch(/text-muted-foreground/);

    mockStream([ev({ role: "user", actor: "operator", text: "Anything?", status: "fleet_error", outcome: OUTCOME.FAILED })]);
    view.rerender(threadElement());
    expect(within(replyRow()).getByText("Couldn’t complete this request")).toBeTruthy();
    expect(replyRow().getAttribute("data-failed")).toBe("true");
    // The failure carries its own mark, so it never reads as a short reply.
    expect(within(replyRow()).getByRole("button", {name: "View details"})).toBeTruthy();
  });

  it("should give an integration turn a reply row once it has only called tools", () => {
    mockStream([ev({
      id: "evt_hook", role: "system", actor: "webhook:github", text: "PR opened", status: "received",
      tools: [{ name: "read_file", startedAtMs: TOOL_STARTED_AT_MS, ms: null, done: false }],
    })]);
    renderThread();
    // The tick stays the trigger; the tool row belongs to the fleet's reply.
    expect(screen.getByText("PR opened")).toBeTruthy();
    fireEvent.click(within(replyRow()).getByRole("button", { name: /^Tool activity:/ }));
    const calls = within(replyRow()).getByRole("list", { name: TOOL_CALLS });
    fireEvent.click(within(calls).getByRole("button", {name: /using read_file/i}));
    expect(within(calls).getByText("Action · read_file")).toBeTruthy();
  });

  it("preserves a partial answer and shows a separate actionable failure", () => {
    mockStream([ev({ role: "assistant", actor: "fleet", status: "fleet_error", reply: "**429** from the provider" })]);
    renderThread();
    expect(replyRow().textContent).toContain("429 from the provider");
    expect(replyRow().querySelector("strong")?.textContent).toBe("429");
    expect(replyRow().getAttribute("data-failed")).toBe("true");
    expect(within(replyRow()).getByText("Couldn’t complete this request")).toBeTruthy();
  });

  it("test_indicator_verb_and_accessible_name", () => {
    mockStream([ev({ id: "evt_working", role: "user", actor: "operator", text: "Run it", status: "received" })]);
    renderThread();
    const working = within(replyRow()).getByRole("status", { name: "Working" });
    expect(working.querySelectorAll(".chat-reply-dots > span")).toHaveLength(3);
    expect(working.querySelector(".chat-reply-dots")?.getAttribute("aria-hidden")).toBe("true");
  });
});
