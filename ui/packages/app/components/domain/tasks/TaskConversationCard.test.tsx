import type { TaskRunProgressData } from "./TaskRunProgress";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { evt } from "@/tests/helpers/fleet-stream-fixtures";
import { detail, DURABLE_TASK_IDS, summary } from "@/tests/helpers/task-reads";
import { FleetDurableTaskProvider } from "./FleetTaskProvider";
import { DurableTaskPanel } from "./TaskPanel";
import { TaskConversationCard } from "./TaskConversationCard";
import { revealTaskCard, TaskAnnotation } from "./TaskCardLinks";

afterEach(() => {cleanup(); vi.unstubAllGlobals();});
const scope = {workspaceId: "work", fleetId: "fleet", subject: "owner", revision: 0};
const task = summary(undefined, "blocked");
const turns = [evt({id: "t1", durableTaskId: task.id})];

function Attempt({row, progress}: {row: string; progress?: TaskRunProgressData}) {
  return <article>
    <TaskAnnotation taskId={task.id} messageId={row} title={task.title} answer={row} />
    <TaskConversationCard taskId={task.id} messageId={row} progress={progress} />{row}
  </article>;
}

function Conversation({rows, archived = false, revision = 0, showProgress = false}: {rows: string[]; archived?: boolean; revision?: number; showProgress?: boolean}) {
  const progress = showProgress ? {content: [], activity: null, outcome: "Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress.",
    running: false, stopped: true} : undefined;
  return <FleetDurableTaskProvider {...scope} revision={revision} turns={turns} readOnly={archived}>
    <section aria-label="Replies">{rows.map(row => <Attempt key={row} row={row} progress={progress} />)}</section>
    <DurableTaskPanel {...scope} />
  </FleetDurableTaskProvider>;
}

it("opens and focuses the single task editor from Summary while every attempt stays readable", async () => {
  const network = vi.fn<typeof fetch>().mockImplementation(async input => Response.json(typeof input === "string" && input.endsWith("/durable_tasks")
    ? {items: [task], next_cursor: null} : detail(task), {headers: {etag: `"${"a".repeat(64)}"`}}));
  vi.stubGlobal("fetch", network);
  const view = render(<Conversation rows={["Original attempt", "Follow-up attempt"]} />);
  const replies = within(screen.getByRole("region", {name: "Replies"}));
  const work = within(await screen.findByRole("region", {name: "Durable tasks"}));
  const jump = work.getByRole("button", {name: /PR #123 repair/});
  expect(await work.findByText(detail(task).context.objective)).toBeTruthy();
  expect(work.getByText("2 runs")).toBeTruthy();
  const latest = work.getByRole("button", {name: "Latest update"});
  expect(work.getByText("Follow-up attempt")).toBeTruthy();
  fireEvent.click(latest);
  expect(document.activeElement?.closest("article")).toBe(replies.getByText("Follow-up attempt").closest("article"));
  const card = await replies.findByRole("button", {expanded: true, name: /PR #123 repair/});
  expect(work.queryByRole("button", {name: "Cancel"})).toBeNull();
  fireEvent.click(card);
  expect(card.getAttribute("aria-expanded")).toBe("false");
  for (const row of ["Original attempt", "Follow-up attempt"]) expect(replies.getByText(row)).toBeTruthy();
  fireEvent.click(jump);
  expect(document.activeElement).toBe(card);
  expect(card.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(jump);
  expect(card.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(await replies.findByText("Goal and checks"));
  fireEvent.click(await replies.findByRole("button", {name: /^Edit completion check 1/}));
  const draft = replies.getByRole<HTMLTextAreaElement>("textbox");
  fireEvent.change(draft, {target: {value: "A more precise check"}});
  view.rerender(<Conversation rows={["Earlier attempt", "Original attempt", "Follow-up attempt"]} />);
  expect(replies.getByRole<HTMLTextAreaElement>("textbox")).toBe(draft);
  expect(draft.value).toBe("A more precise check");
  fireEvent.keyDown(draft, {key: "Escape"});
  expect(document.activeElement).toBe(replies.getByRole("button", {name: /^Edit completion check 1/}));
  fireEvent.click(latest);
  expect(document.activeElement?.closest("article")).toBe(replies.getByText("Follow-up attempt").closest("article"));
  expect(network).toHaveBeenCalledTimes(2);
  view.rerender(<Conversation rows={["Follow-up attempt"]} archived />);
  expect(await replies.findByRole("button", {expanded: true, name: /PR #123 repair/})).toBeTruthy();
  expect(replies.queryByRole("button", {name: "Cancel"})).toBeNull();
  view.rerender(<Conversation rows={[]} />);
  expect(await within(screen.getByRole("region", {name: "Durable tasks"})).findByRole("button", {expanded: false, name: /PR #123 repair/})).toBeTruthy();
  revealTaskCard({current: null});
});

it("tries the same stopped task again from its saved progress and leaves the stopped run readable", async () => {
  const pending = Promise.withResolvers<Response>();
  const saved = detail(task, task.id);
  const headers = {etag: `"${"a".repeat(64)}"`};
  let current = task;
  const network = vi.fn<typeof fetch>().mockImplementation(async (input, init) => {
    if (init?.method === "PATCH") return pending.promise;
    const isList = typeof input === "string" && input.endsWith("/durable_tasks");
    return Response.json(isList ? {items: [current], next_cursor: null} : detail(current, task.id), {headers});
  });
  vi.stubGlobal("fetch", network);
  render(<Conversation rows={["Stopped attempt"]} showProgress />);
  const replies = within(screen.getByRole("region", {name: "Replies"}));
  const tryAgain = await replies.findByRole("button", {name: "Try again"});
  expect(replies.getByText("Progress saved. You can try again from here.")).toBeTruthy();
  expect(replies.getByText("Someone stopped the run.")).toBeTruthy();
  tryAgain.focus();
  fireEvent.click(tryAgain);
  expect(replies.getByText("Trying again…")).toBeTruthy();
  const request = network.mock.calls.find(([, init]) => init?.method === "PATCH");
  expect(request?.[1]?.body).toBe(JSON.stringify({state: "ready", expected_generation: 1}));
  current = {...task, status: "ready", generation: 2, resource_version: 2};
  pending.resolve(Response.json({...saved, resource_version: 2, context: {...saved.context, generation: 2, state: "ready"}}, {headers}));
  await waitFor(() => expect(replies.queryByRole("button", {name: "Try again"})).toBeNull());
  expect(document.activeElement).toBe(replies.getByRole("button", {name: "PR #123 repair Queued"}));
  expect(screen.getByRole<HTMLButtonElement>("button", {name: "Pause"}).disabled).toBe(false);
  expect(replies.getByText("Someone stopped the run.")).toBeTruthy();
  expect(replies.getByText("Stopped attempt")).toBeTruthy();
});

it("keeps one live set of controls and attributes the final goal and checkpoint only to the retry", async () => {
  let current = summary(task.id, "running", 2);
  vi.stubGlobal("fetch", vi.fn(async (path: string) => Response.json(path.endsWith("/durable_tasks")
    ? {items: [current], next_cursor: null} : detail(current, current.status === "done" ? current.id : null),
    {headers: {etag: `"${"a".repeat(64)}"`}})));
  const check = {items: [{kind: "durable_task_decision_completed", progress: {
    activity_id: task.id, durable_task_id: task.id, source_turn_id: null, operation: "goal", phase: "recorded",
    provider: null, model: null, completed: 1, total: 1,
  }}]};
  const progress = {content: [], running: false, stopped: false, outcome: "", activity: check};
  const attempts = () => <FleetDurableTaskProvider {...scope} revision={current.resource_version} turns={turns}>
    <Attempt row="First" progress={progress} />
    <Attempt row="Stopped" progress={{...progress, stopped: true}} />
    <Attempt row="Retry" progress={{...progress, running: current.status === "running"}} />
    <DurableTaskPanel {...scope} />
  </FleetDurableTaskProvider>;
  const view = render(attempts());
  expect(await screen.findByRole("button", {name: "Pause"})).toBeTruthy();
  current = summary(task.id, "done", 3);
  view.rerender(attempts());
  const [first, stopped, retry] = screen.getAllByRole("article");
  if (!first || !stopped || !retry) throw new Error("Missing task attempt");
  expect(await within(retry).findByText("Passed")).toBeTruthy();
  expect(await within(retry).findByText("Progress saved")).toBeTruthy();
  expect(within(first).getByText("Recorded")).toBeTruthy();
  expect(within(stopped).getByText("Didn’t finish")).toBeTruthy();
  expect(screen.getAllByText("Progress saved")).toHaveLength(1);
  expect(screen.getAllByText("Passed")).toHaveLength(1);
  expect(screen.queryByRole("button", {name: "Pause"})).toBeNull();
});

it("retains the terminal task's goal and repository progress from a native turn binding", async () => {
  const done = summary(task.id, "done", 4);
  const saved = detail(done, done.id);
  const target = {kind: "existing_pr", repository: "api/console", number: 123, branch: "repair",
    head: "a".repeat(40), tree: "b".repeat(40), url: "https://github.com/api/console/pull/123"};
  const network = vi.fn<typeof fetch>().mockImplementation(async input => Response.json(typeof input === "string" && input.endsWith("/durable_tasks")
    ? {items: [], next_cursor: null} : {...saved, context: {...saved.context, target}}));
  vi.stubGlobal("fetch", network);
  render(<Conversation rows={["Published the repair"]} />);
  const replies = within(screen.getByRole("region", {name: "Replies"}));
  expect(await replies.findByRole("button", {expanded: true, name: /PR #123 repair.*Done/})).toBeTruthy();
  const disclosure = await replies.findByText("Goal and checks");
  fireEvent.click(disclosure);
  const details = disclosure.closest("details");
  if (!details) throw new Error("Missing goal disclosure");
  const goal = within(details);
  expect(goal.getByRole("link", {name: "api/console #123"}).getAttribute("href")).toBe(target.url);
  expect(replies.getAllByRole("link", {name: "api/console #123"})).toHaveLength(1);
  expect(replies.getByText(target.head)).toBeTruthy();
  expect(replies.queryByRole("button", {name: /^Edit completion check/})).toBeNull();
  expect(screen.queryByRole("region", {name: "Durable tasks"})).toBeNull();
  await waitFor(() => expect(network).toHaveBeenCalledTimes(2));
});

it("places a newer blocked detail ahead of the list's waiting work and shows the same state in chat", async () => {
  const first = summary(DURABLE_TASK_IDS[1], "waiting");
  const initial = summary(task.id, "running");
  const latest = summary(task.id, "blocked", 2);
  vi.stubGlobal("fetch", vi.fn(async (path: string) => Response.json(path.endsWith("/durable_tasks") ? {items: [first, initial], next_cursor: null}
    : detail(path.endsWith(first.id) ? first : latest))));
  render(<Conversation rows={["Checked the result"]} />);
  const work = within(await screen.findByRole("region", {name: "Durable tasks"}));
  const blocked = await work.findByRole("button", {name: "PR #123 repair Blocked"});
  expect(work.getAllByRole("button", {name: /PR #/})[0]).toBe(blocked);
  expect(within(screen.getByRole("region", {name: "Replies"})).getByRole("button", {expanded: true, name: "PR #123 repair Stopped"})).toBeTruthy();
});

it("keeps a Summary draft in place when its first chat reply arrives", async () => {
  const network = vi.fn<typeof fetch>().mockImplementation(async input => Response.json(typeof input === "string" && input.endsWith("/durable_tasks")
    ? {items: [task], next_cursor: null} : detail(task), {headers: {etag: `"${"a".repeat(64)}"`}}));
  vi.stubGlobal("fetch", network);
  const view = render(<Conversation rows={[]} />);
  const summary = within(await screen.findByRole("region", {name: "Durable tasks"}));
  const heading = await summary.findByRole("button", {name: /PR #123 repair/});
  fireEvent.click(heading);
  fireEvent.click(await summary.findByText("Goal and checks"));
  fireEvent.click(await summary.findByRole("button", {name: /^Edit completion check 1/}));
  const draft = summary.getByRole<HTMLTextAreaElement>("textbox");
  draft.focus();
  fireEvent.change(draft, {target: {value: "Keep this exact check"}});
  view.rerender(<Conversation rows={["First attempt"]} />);
  const replies = within(screen.getByRole("region", {name: "Replies"}));
  expect(replies.getByText("First attempt")).toBeTruthy();
  expect(summary.queryByDisplayValue("Keep this exact check")).toBe(draft);
  expect(document.activeElement).toBe(draft);
  expect(replies.queryByRole("button", {name: /PR #123 repair/})).toBeNull();
  expect(network.mock.calls.some(([, init]) => init?.method === "PATCH")).toBe(false);
  fireEvent.keyDown(draft, {key: "Escape"});
  fireEvent.click(heading);
  const chatCard = await replies.findByRole("button", {name: /PR #123 repair/});
  fireEvent.click(summary.getByRole("button", {name: /PR #123 repair/}));
  expect(document.activeElement).toBe(chatCard);
});
