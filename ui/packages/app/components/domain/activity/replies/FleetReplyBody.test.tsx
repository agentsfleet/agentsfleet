import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { AssistantRuntimeProvider, ThreadPrimitive, useExternalStoreRuntime } from "@assistant-ui/react";
import { detail, summary } from "@/tests/helpers/task-reads";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { AGENTSFLEET_TURN_STATUS } from "@/lib/streaming/fleet-stream-row";
import { FleetDurableTaskProvider } from "@/components/domain/tasks/FleetTaskProvider";
import { DurableTaskPanel } from "@/components/domain/tasks/TaskPanel";
import type { ReplyContext } from "./fleet-reply-content";
import { renderReplyPart } from "./FleetReplyParts";
import { SETTLED_REPLY_STATUS, SPOKEN_REPLY_MAX_CHARS, SettledReplyStatus, spokenSummary } from "./FleetReplyAnnouncements";
import { renderFleetMessage } from "../messages/fleetMessageRenderers";
import { FleetLiveUpdates } from "../../conversation/chrome/FleetLiveUpdates";
import { toReplyMessage } from "./fleetReplyMessage";
import { convertTurn } from "../../conversation/stream/useFleetTurnStream";

const REPLY: ReplyContext = {
  running: false,
  queued: false,
  turnId: "e1",
  reasoning: "",
  span: { startedAtMs: null, endedAtMs: null },
  content: [],
};
const COMPLETE = "complete";

type PartInfo = Parameters<typeof renderReplyPart>[0];
const REPLY_TEXT = "Opened the PR.";
type ReplyFields = Pick<FleetTurn, "effortNotice" | "tokens" | "wallMs" | "costNanos" | "replyRecovering" | "durableTaskActivity" | "durableTaskId" | "durableTaskTitle" | "awaitingActivity" | "observedStart" | "tools">;

// One fleet reply through the real renderer, with no transcript around it.
function Transcriptless({ status, text = REPLY_TEXT, restarted = false, announce = false, attempt = "2", fields }: { status: FleetTurn["status"]; text?: string; restarted?: boolean; announce?: boolean; attempt?: string; fields?: Partial<ReplyFields> }) {
  const turn: FleetTurn = {
    id: REPLY.turnId, role: "assistant", actor: "fleet", text: "", reply: text, outcome: "",
    failureLabel: null, failureDetail: null, createdAt: new Date(0), status, runRestarted: restarted ? true : undefined,
    ...(restarted ? { restartAttempt: attempt } : {}),
    ...fields,
  };
  const runtime = useExternalStoreRuntime<FleetTurn>({
    isRunning: false,
    messages: [turn],
    convertMessage: (row) => toReplyMessage(convertTurn(row), row),
    onNew: async () => {},
  });
  const reply = (
    <AssistantRuntimeProvider runtime={runtime}>
      <ThreadPrimitive.Messages>{renderFleetMessage}</ThreadPrimitive.Messages>
    </AssistantRuntimeProvider>
  );
  return announce ? <SettledReplyStatus>{reply}</SettledReplyStatus> : reply;
}

function serveTask(task: ReturnType<typeof summary>, record = detail(task)) {
  vi.stubGlobal("fetch", async (path: string) => Response.json(path.endsWith("/durable_tasks")
    ? {items: [task], next_cursor: null} : record));
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
it("places the model default notice above the settled answer without remounting its text", async () => {
  const partial = `${REPLY_TEXT}\n\n**Merged`;
  const view = render(<Transcriptless status="received" text={partial} />);
  // The fallback already displays the first paragraph. Only Streamdown repairs the unfinished emphasis.
  await screen.findByText("Merged", {selector: "strong"});
  const paragraph = screen.getByText(REPLY_TEXT);
  const effortNotice = "Medium is unavailable. Used model default (High).";
  expect(screen.queryByText(effortNotice)).toBeNull();
  view.rerender(<Transcriptless status="processed" text={partial + "**"} fields={{effortNotice}} />);
  const notice = await screen.findByText(effortNotice, {selector: "output"});
  expect(screen.getByText(REPLY_TEXT)).toBe(paragraph);
  expect(notice.compareDocumentPosition(paragraph) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getByRole("button", {name: "Copy reply"})).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("settles partial Markdown without losing leading code indentation or remounting a finished paragraph", async () => {
  const prefix = "    echo first\n\nReady\n\n";
  const view = render(<Transcriptless status="received" text={prefix + "**steady"} />);
  // Only Streamdown repairs an unfinished emphasis marker. Wait for the live
  // renderer before checking that a completed paragraph survives later chunks.
  await screen.findByText("steady", {selector: "strong"});
  const paragraph = screen.getByText("Ready");
  expect(view.container.querySelector("pre code")?.textContent).toContain("echo first");
  view.rerender(<Transcriptless status="received" text={prefix + "**steady** and growing"} />);
  await screen.findByText("and growing", {exact: false});
  expect(screen.getByText("Ready")).toBe(paragraph);
  const final = prefix + "**steady** and growing\n\n|a|b|\n|:-|--:|\n|1|2|";
  view.rerender(<Transcriptless status="processed" text={final} />);
  await screen.findByRole("table");
  expect(screen.getByText("Ready")).toBe(paragraph);
  expect(screen.getByText("steady").tagName).toBe("STRONG");
  expect(view.container.querySelector<HTMLTableCellElement>("td:last-child")?.style.textAlign).toBe("right");
});

it("keeps unbound workspace links inert alongside external citations", async () => {
  render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED}
    text="[Local report](/workspace/report.csv) [Citation](https://example.org/report)" />);
  expect((await screen.findByText("Local report")).closest("a")).toBeNull();
  expect(screen.getByRole("link", {name: "Citation"}).getAttribute("href")).toBe("https://example.org/report");
});

describe("renderReplyPart", () => {
  it("keeps an image without a preview readable without interpreting its payload", () => {
    const image: PartInfo = { part: { type: "image", image: "javascript:alert(1)", status: { type: COMPLETE } }, children: null };
    const { container } = render(renderReplyPart(image, REPLY));
    expect(screen.getByText("Activity details · Preview unavailable.")).toBeTruthy();
    expect(container.querySelector("img, a, script")).toBeNull();
    expect(container.textContent).not.toContain("javascript:");
  });
});

describe("a reply's settling", () => {
  it("separates a confirmed admission from the start of a run", () => {
    const status = AGENTSFLEET_TURN_STATUS.RECEIVED;
    const view = render(<Transcriptless status={status} text="" fields={{observedStart: "queued"}} />);
    expect(screen.getByRole("status", {name: "Queued"})).toBeTruthy();
    view.rerender(<Transcriptless status={status} text="" fields={{observedStart: "received"}} />);
    expect(screen.getByRole("status", {name: "Working"})).toBeTruthy();
  });

  it("holds the last confirmed tool and text until activity resumes", () => {
    const status = AGENTSFLEET_TURN_STATUS.RECEIVED;
    const tools: NonNullable<FleetTurn["tools"]> = [{
      name: "run_command", args: {command_line: "bun test"}, startedAtMs: 0, ms: null, done: false,
    }];
    const reply = (paused: boolean, awaitingActivity = false) => <FleetLiveUpdates paused={paused}>
      <Transcriptless status={status} fields={{tools, awaitingActivity: awaitingActivity ? true : undefined}} />
    </FleetLiveUpdates>;
    const view = render(reply(true));
    expect(screen.getByText(REPLY_TEXT)).toBeTruthy();
    expect(screen.getByText("Last confirmed activity")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: /^Tool activity: Last confirmed tool activity/}));
    const call = view.container.querySelector("[data-command-heading]");
    expect(call?.textContent).toContain("Last confirmed activity");
    expect(call?.querySelector("[data-chat-loading]")?.getAttribute("data-chat-loading")).toBe("false");
    expect(screen.queryByLabelText("streaming")).toBeNull();
    expect(view.container.querySelector(".fleet-arriving-text")).toBeNull();

    view.rerender(reply(false, true));
    expect(screen.getByText("Live updates restored · Waiting for the next update")).toBeTruthy();
    expect(screen.getByText("Last confirmed tool activity")).toBeTruthy();
    expect(call?.querySelector("[data-chat-loading]")?.getAttribute("data-chat-loading")).toBe("false");

    view.rerender(reply(false));
    expect(screen.queryByText(/Last confirmed/)).toBeNull();
    expect(screen.queryByText(/Live updates restored/)).toBeNull();
    expect(screen.getByLabelText("streaming")).toBeTruthy();
  });

  it("announces each observed restart once while keeping streamed output quiet", () => {
    const status = AGENTSFLEET_TURN_STATUS.RECEIVED;
    const view = render(<Transcriptless status={status} announce />);
    const spoken = screen.getByTestId(SETTLED_REPLY_STATUS);
    expect(spoken.textContent).toBe("");
    view.rerender(<Transcriptless status={status} announce restarted />);
    expect(spoken.textContent).toBe("Run restarted.");
    const first = spoken.firstChild;
    view.rerender(<Transcriptless status={status} text="new streamed text" announce restarted />);
    expect(spoken.firstChild).toBe(first);
    view.rerender(<Transcriptless status={status} announce restarted attempt="3" />);
    expect(spoken.textContent).toBe("Run restarted.");
    expect(spoken.firstChild).not.toBe(first);
  });

  it("shows a restart on its existing reply and keeps the marker after settlement", () => {
    const view = render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.RECEIVED} restarted />);
    expect(screen.getByText("Run restarted")).toBeTruthy();
    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} restarted />);
    expect(screen.getByText("Run restarted")).toBeTruthy();
    expect(screen.getByText(REPLY_TEXT)).toBeTruthy();
  });

  it("keeps selected reply text attached when the run completes", () => {
    const view = render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.RECEIVED} />);
    const paragraph = screen.getByText(REPLY_TEXT);
    const range = document.createRange();
    range.selectNodeContents(paragraph);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);

    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} />);

    expect(paragraph.isConnected).toBe(true);
    expect(screen.getByText(REPLY_TEXT)).toBe(paragraph);
    expect(selection?.toString()).toBe(REPLY_TEXT);
  });

  it("settles with nothing to announce to when no transcript is around it", () => {
    const view = render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.RECEIVED} />);
    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} />);
    expect(screen.getByText(REPLY_TEXT)).toBeTruthy();
    expect(screen.queryByTestId(SETTLED_REPLY_STATUS)).toBeNull();
  });

  it("settles a plain reply with copy controls and without a metering receipt", () => {
    render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} fields={{tokens: 290, wallMs: 693, costNanos: "100000"}} />);
    expect(screen.getByText(REPLY_TEXT)).toBeTruthy();
    expect(screen.getByRole("button", {name: "Copy reply"})).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
    expect(screen.queryByText(/Worked for|Work completed|Reported cost/)).toBeNull();
  });

  it("keeps task history inline through progress, reconciliation and settlement", async () => {
    const durableTaskActivity: FleetTurn["durableTaskActivity"] = {items: [{kind: "durable_task_decision_completed", progress: {
      activity_id: "019f0000-0000-7000-8000-000000000001", durable_task_id: null, source_turn_id: null,
      operation: "goal", phase: "recorded", provider: null, model: null, completed: 1, total: 1,
    }}]};
    const view = render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.RECEIVED} fields={{durableTaskActivity}} />);
    const disclosure = screen.getByText("Technical details (1 entry)");
    expect(screen.queryByText("Assessment recorded · goal progress")).toBeNull();
    fireEvent.click(disclosure);
    expect(await screen.findByText("Assessment recorded · goal progress")).toBeTruthy();
    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} text="" fields={{durableTaskActivity, replyRecovering: true}} />);
    expect(screen.getByText(/Loading final reply/)).toBeTruthy();
    expect(screen.getByRole("region", {name: "Task activity"})).toBeTruthy();
    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} fields={{durableTaskActivity}} />);
    const history = within(screen.getByRole("region", {name: "Task activity"}));
    expect(history.getAllByText("Assessment recorded · goal progress")).toHaveLength(1);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(history.queryByText("Reported cost")).toBeNull();
  });

  it.each(["turn binding", "activity record"])("resolves the recorded task card from a %s and only labels bound replies", async source => {
    const task = summary(undefined, "blocked");
    const fields: Partial<ReplyFields> = source === "turn binding" ? {durableTaskId: task.id}
      : {durableTaskActivity: {items: [{kind: "durable_task_transfer_progress", progress: {activity_id: task.id, durable_task_id: task.id,
        source_turn_id: null, operation: "capture", phase: "saved", provider: null, model: null, completed: 1, total: 1}}]}};
    serveTask(task);
    render(<FleetDurableTaskProvider workspaceId="workspace" fleetId="fleet" subject="owner" revision={0}>
      <Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} fields={fields} />
    </FleetDurableTaskProvider>);
    expect(await screen.findByRole("button", {expanded: true, name: "PR #123 repair Stopped"})).toBeTruthy();
    expect(screen.getByText(REPLY_TEXT)).toBeTruthy();
    const header = within(screen.getByTestId("chat-message-header"));
    expect(Boolean(header.queryByText(task.title))).toBe(source === "turn binding");
  });

  it("refreshes the latest task update when a streamed answer settles", async () => {
    const task = summary(undefined, "running");
    const scope = {workspaceId: "workspace", fleetId: "fleet", subject: "owner", revision: 0};
    serveTask(task);
    const conversation = (status: FleetTurn["status"]) => <FleetDurableTaskProvider {...scope}>
      <Transcriptless status={status} fields={{durableTaskId: task.id}} />
      <DurableTaskPanel {...scope} />
    </FleetDurableTaskProvider>;
    const view = render(conversation(AGENTSFLEET_TURN_STATUS.RECEIVED));
    const work = within(await screen.findByRole("region", {name: "Durable tasks"}));
    expect(work.queryByText(REPLY_TEXT)).toBeNull();
    view.rerender(conversation(AGENTSFLEET_TURN_STATUS.PROCESSED));
    expect(await work.findByText(REPLY_TEXT)).toBeTruthy();
    fireEvent.click(work.getByRole("button", {name: "Latest update"}));
    expect(screen.getByTestId("chat-message-header").contains(document.activeElement)).toBe(true);
  });

  it("previews a task’s unanswered question in Summary and clears it when only other tools remain", async () => {
    const task = summary();
    const firstRun = detail(task);
    firstRun.context.usage.runs = 1;
    const scope = {workspaceId: "workspace", fleetId: "fleet", subject: "owner", revision: 0};
    const question = "Should I retry with the new callback?";
    const ask = {name: "ask_user", args: {question}, startedAtMs: 1, ms: null, done: false};
    const command = {name: "run_command", args: {command_line: "bun test"}, startedAtMs: 0, ms: 1, done: true};
    serveTask(task, firstRun);
    const conversation = (tools: FleetTurn["tools"]) => <FleetDurableTaskProvider {...scope}>
      <Transcriptless status="processed" text="" fields={{durableTaskId: task.id, tools}} />
      <DurableTaskPanel {...scope} />
    </FleetDurableTaskProvider>;
    const view = render(conversation([command, ask]));
    const work = within(await screen.findByRole("region", {name: "Durable tasks"}));
    expect(await work.findByText(question)).toBeTruthy();
    expect(await work.findByText("1 run")).toBeTruthy();
    view.rerender(conversation([command]));
    expect(work.queryByText(question)).toBeNull();
    expect(work.getByRole("button", {name: "Latest update"})).toBeTruthy();
  });

  it("uses the saved task title without inventing a task state when details are unavailable", () => {
    render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED}
      fields={{durableTaskId: summary().id, durableTaskTitle: "lint-fixer"}} />);
    expect(within(screen.getByTestId("chat-message-header")).getByText("lint-fixer")).toBeTruthy();
    expect(screen.queryByTestId("task-run-state")).toBeNull();
    expect(screen.getByText(REPLY_TEXT)).toBeTruthy();
  });

  it("only shows the runner’s stop notice once and keeps the actual report readable", () => {
    const task = summary(undefined, "blocked");
    const fields = {durableTaskId: task.id, durableTaskTitle: task.title};
    const view = render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.GATE_BLOCKED}
      text="Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress." fields={fields} />);
    expect(screen.getByText("Someone stopped the run.")).toBeTruthy();
    expect(screen.queryByText("Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress.")).toBeNull();
    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.GATE_BLOCKED}
      text="The draft is ready for review." fields={fields} />);
    expect(screen.getByText("The draft is ready for review.")).toBeTruthy();
    view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.GATE_BLOCKED}
      text="Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress." fields={{durableTaskId: task.id}} />);
    expect(screen.getByText("Someone stopped the run.")).toBeTruthy();
  });
});

describe("spokenSummary", () => {
  it("reads markdown as plain words", () => {
    const markdown = [
      "# Deployed",
      "",
      "> Ran **all** the `checks` on _main_ ~~twice~~.",
      "",
      "- Opened [the PR](https://example.test/pr/1) ![chart](c.png)",
      "1. Kept `fleet_id` and __init__ as written",
      "",
      "---",
      "```ts",
      "const ok = true;",
      "```",
      "| a | b |",
    ].join("\n");
    expect(spokenSummary(markdown)).toBe(
      "Deployed Ran all the checks on main twice. Opened the PR chart Kept fleet_id and init as written const ok = true; a b",
    );
  });

  it("bounds a long reply at the cap", () => {
    const long = "word ".repeat(SPOKEN_REPLY_MAX_CHARS);
    const spoken = spokenSummary(long);
    expect(spoken).toBe(`${long.slice(0, SPOKEN_REPLY_MAX_CHARS)}…`);
    expect(spokenSummary("  Done.  ")).toBe("Done.");
  });
});

it("resolves a late reference without replacing earlier reply text", () => {
  const first = "First paragraph.\n\nRead [docs][guide].\n\nStill writing";
  const view = render(<Transcriptless status={AGENTSFLEET_TURN_STATUS.RECEIVED} text={first} />);
  const paragraph = screen.getByText("First paragraph.");
  const final = "First paragraph.\n\nRead [docs][guide].\n\nFinal answer.\n\n[guide]: https://example.com/guide";
  view.rerender(<Transcriptless status={AGENTSFLEET_TURN_STATUS.PROCESSED} text={final} />);
  expect(screen.getByText("First paragraph.")).toBe(paragraph);
  expect(screen.getByRole("link", { name: "docs" }).getAttribute("href")).toBe("https://example.com/guide");
  expect(screen.getByText("Final answer.")).toBeTruthy();
  expect(screen.queryByText("Still writing")).toBeNull();
});

it("reports shared memory refusal without revealing the memory call or private content", () => {
  const view = render(<Transcriptless status="processed" fields={{tools: [{name: "memory_recall", status: "failed",
    done: true, startedAtMs: 0, ms: 20, args: {key: "private-key"}, outputHead: "[shared_memory_not_granted] private-result"}]}} />);
  expect(screen.getByText("Shared memory access wasn’t granted.")).toBeTruthy();
  expect(view.container.textContent).not.toMatch(/memory_recall|private-key|private-result/);
  expect(view.container.querySelector(".text-fleet-failure")).toBeNull();
});

it("keeps nested prose, code, list numbering and emphasis through streaming, settlement and reload", () => {
  const text = "3. **Scope**\n   - Keep `title.trim()` and *punctuation*.\n\nNext paragraph.";
  const view = render(<Transcriptless status="received" text={text} />);
  function assertProse() {
    const list = view.container.querySelector('ol[start="3"]');
    expect(list?.querySelector("li strong")?.textContent).toBe("Scope");
    expect(list?.querySelector("li ul li code.fleet-inline-code")?.textContent).toBe("title.trim()");
    expect(list?.querySelector("li ul li em")?.textContent).toBe("punctuation");
    expect(screen.getByText("Next paragraph.").closest("p")?.textContent).toBe("Next paragraph.");
  }
  assertProse();
  view.rerender(<Transcriptless status="processed" text={text} />);
  assertProse();
  view.rerender(<Transcriptless key="reload" status="processed" text={text} />);
  assertProse();
});
