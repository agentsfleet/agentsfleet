import type { DurableTaskSummary } from "@/lib/api/tasks";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DurableTaskPanel } from "./TaskPanel";
import { useFleetTurnStream } from "../conversation/stream/useFleetTurnStream";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { __resetRegistryForTests, streamWrapper } from "@/tests/helpers/fleet-streams";
import { DURABLE_TASK_IDS, detail, summary } from "@/tests/helpers/task-reads";
vi.mock("@/lib/actions/fleet-approvals", () => ({listApprovalsAction: async () => ({ok: false, status: 503, error: "Unavailable"})}));
const SCOPE = {workspaceId: "workspace", fleetId: "linkwarden", subject: "indy", revision: 0};
beforeEach(() => {FakeEventSource.install(); __resetRegistryForTests();});
afterEach(() => {cleanup(); __resetRegistryForTests(); FakeEventSource.uninstall(); vi.unstubAllGlobals();});
function LiveWork() {
  const stream = useFleetTurnStream(SCOPE.workspaceId, SCOPE.fleetId, []);
  return <DurableTaskPanel {...SCOPE} revision={stream.durableTasksSeq} turns={stream.turns} />;
}
function page(items: DurableTaskSummary[]): Response {return Response.json({items, next_cursor: null});}
function requestPath(input: RequestInfo | URL): string {
  return typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
}
function isTaskList(input: RequestInfo | URL): boolean {
  const path = requestPath(input);
  return path.endsWith("/durable_tasks") || path.includes("/durable_tasks?");
}

it("reconciles stream readiness without opening a task", async () => {
  const network = vi.fn<typeof fetch>().mockResolvedValueOnce(page([]))
    .mockResolvedValueOnce(page([summary()])).mockResolvedValueOnce(Response.json(detail()));
  vi.stubGlobal("fetch", network);
  render(<LiveWork />, {wrapper: streamWrapper});
  await screen.findByText("No outputs yet.");
  act(() => {FakeEventSource.instances[0]!.open(); FakeEventSource.instances[0]!.emit({kind: FRAME_KIND.HELLO, fleet_ids: [SCOPE.fleetId]});});
  const task = await screen.findByRole("button", {name: /PR #123 repair/});
  expect(task.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByText(detail().context.objective)).toBeNull();
  await userEvent.click(task);
  expect(await screen.findByText(detail().context.objective)).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Refresh current work"})).toBeNull();
  await userEvent.click(task);
  expect(task.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByText("Completion checks")).toBeNull();
  expect(network).toHaveBeenCalledTimes(3);
});

it("keeps work keyboard-expandable and rereads the shared evidence on native changes", async () => {
  const tasks = [summary(), summary(DURABLE_TASK_IDS[1], "running"), summary(DURABLE_TASK_IDS[2], "ready")];
  const network = vi.fn<typeof fetch>().mockImplementation(async input => {
    const task = tasks.find(task => requestPath(input).endsWith(task.id));
    return task ? Response.json(detail(task)) : page(tasks);
  });
  vi.stubGlobal("fetch", network);
  render(<LiveWork />, {wrapper: streamWrapper});
  await waitFor(() => expect(network).toHaveBeenCalledTimes(4));
  const waiting = screen.getByRole("button", {name: /PR #123 repair/});
  expect(waiting.getAttribute("aria-expanded")).toBe("false");
  waiting.focus(); await userEvent.keyboard("{Enter}");
  expect(waiting.getAttribute("aria-expanded")).toBe("true");
  await waitFor(() => expect(network.mock.calls.some(([path]) => requestPath(path).endsWith(DURABLE_TASK_IDS[0]))).toBe(true));
  const before = network.mock.calls.length;
  act(() => {
    for (const malformed of [{durable_task_id: "invalid", resource_version: 2}, {durable_task_id: tasks[0]!.id, resource_version: -1}]) {
      FakeEventSource.instances[0]!.emitNamed(FRAME_KIND.DURABLE_TASK_CHANGED, JSON.stringify({kind: FRAME_KIND.DURABLE_TASK_CHANGED, ...malformed}));
    }
  });
  expect(network).toHaveBeenCalledTimes(before);
  tasks[0] = summary(DURABLE_TASK_IDS[0], "running", 2);
  act(() => FakeEventSource.instances[0]!.emit({kind: FRAME_KIND.DURABLE_TASK_CHANGED, durable_task_id: tasks[0]!.id, resource_version: 2}));
  await waitFor(() => expect(network).toHaveBeenCalledTimes(before + 4));
  expect(screen.getAllByRole("button", {expanded: false})).toHaveLength(2);
});

it("keeps the other tasks closed when an expanded task leaves current work", async () => {
  const next = summary(DURABLE_TASK_IDS[1], "running");
  let tasks = [summary(), next];
  vi.stubGlobal("fetch", vi.fn<typeof fetch>().mockImplementation(async input => {
    const task = tasks.find(item => requestPath(input).endsWith(item.id));
    return task ? Response.json(detail(task)) : page(tasks);
  }));
  const view = render(<DurableTaskPanel {...SCOPE} />);
  await userEvent.click(await screen.findByRole("button", {name: /PR #123 repair/, expanded: false}));
  expect(screen.getByRole("button", {name: /PR #124 repair/, expanded: false})).toBeTruthy();
  tasks = [next];
  view.rerender(<DurableTaskPanel {...SCOPE} revision={1} />);
  await waitFor(() => expect(screen.queryByRole("button", {name: /PR #123 repair/})).toBeNull());
  expect(screen.getByRole("button", {name: /PR #124 repair/, expanded: false})).toBeTruthy();
});

it("retains confirmed work during a failed read, then clears it on access loss", async () => {
  let list: Response = page([summary()]);
  const network = vi.fn<typeof fetch>().mockImplementation(async input => isTaskList(input) ? list.clone() : Response.json(detail()));
  vi.stubGlobal("fetch", network);
  const view = render(<DurableTaskPanel {...SCOPE} />);
  await userEvent.click(await screen.findByRole("button", {name: /PR #123 repair/}));
  await screen.findByText("Completion checks");
  list = new Response(null, {status: 503});
  view.rerender(<DurableTaskPanel {...SCOPE} revision={1} />);
  const stale = await screen.findByText("Last confirmed work");
  expect(stale.closest("details")?.open).toBe(false);
  expect(stale.closest('[role="status"]')).toBeTruthy();
  expect(within(screen.getByLabelText("PR #123 repair details")).getByText(detail().context.objective)).toBeTruthy();
  await userEvent.click(stale.closest("summary")!);
  expect(stale.closest("details")?.open).toBe(true);
  expect(screen.getByText(/Last confirmed progress is shown/)).toBeTruthy();
  list = new Response(null, {status: 403});
  await userEvent.click(screen.getByRole("button", {name: "Reload current work"}));
  expect((await screen.findByText("Current work unavailable")).closest("details")?.open).toBe(false);
  expect(screen.queryByText("PR #123 repair")).toBeNull();
  list = page([]);
  view.rerender(<DurableTaskPanel {...SCOPE} revision={2} />);
  await screen.findByText("No outputs yet.");
});

it("shows attached files beside the repositories approved for the fleet", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(page([])));
  const sources = {repositories: ["agentsfleet/docs"], access: "read"} as const;
  render(<DurableTaskPanel {...SCOPE} sources={sources} files={[{id: "file", name: "release.txt"}]} />);
  const section = await screen.findByRole("region", {name: "Sources"});
  await userEvent.click(section.querySelector("summary")!);
  expect(within(section).getByText("release.txt")).toBeTruthy();
  await userEvent.click(within(section).getByText(sources.repositories[0]).closest("summary")!);
  expect(within(section).getByRole("link", {name: "Open agentsfleet/docs on GitHub"})).toHaveProperty("href", "https://github.com/agentsfleet/docs");
});

it.each([[1, "Request details unavailable."], [2, "Request details unavailable."]] as const)("keeps %s stream-confirmed approvals through task failures but clears them on access loss", async (count, label) => {
  const network = vi.fn<typeof fetch>().mockResolvedValue(new Response(null, {status: 503}));
  vi.stubGlobal("fetch", network);
  const approvals = {count, href: "/w/workspace/fleets/fleet#fleet-approvals"};
  const view = render(<DurableTaskPanel {...SCOPE} approvals={approvals} />);
  expect(await screen.findByText(label)).toBeTruthy();
  await screen.findByText("Current work unavailable");
  expect(screen.getByText(label)).toBeTruthy();
  network.mockResolvedValue(new Response(null, {status: 403}));
  view.rerender(<DurableTaskPanel {...SCOPE} revision={1} approvals={approvals} />);
  await waitFor(() => expect(screen.queryByText(label)).toBeNull());
  const pending = Promise.withResolvers<Response>(); network.mockReturnValue(pending.promise);
  await userEvent.click(screen.getByText("Current work unavailable").closest("summary")!);
  await userEvent.click(screen.getByRole("button", {name: "Reload current work"}));
  expect(screen.queryByText(label)).toBeNull();
  await act(async () => pending.resolve(new Response(null, {status: 503})));
  expect(screen.queryByText(label)).toBeNull();
  network.mockResolvedValue(page([]));
  await userEvent.click(screen.getByText("Current work unavailable").closest("summary")!);
  await userEvent.click(screen.getByRole("button", {name: "Reload current work"}));
  expect(await screen.findByText(label)).toBeTruthy();
  view.rerender(<DurableTaskPanel {...SCOPE} subject={null} approvals={approvals} />);
  expect(screen.queryByText(label)).toBeNull();
});

it("recovers failed details and preserves previous evidence until a missing response removes it", async () => {
  let response = new Response(null, {status: 503});
  vi.stubGlobal("fetch", vi.fn<typeof fetch>().mockImplementation(async input => isTaskList(input) ? page([summary()]) : response.clone()));
  const view = render(<DurableTaskPanel {...SCOPE} />);
  await userEvent.click(await screen.findByRole("button", {name: /PR #123 repair/}));
  expect(await screen.findByText("Couldn’t load task details.")).toBeTruthy();
  response = Response.json(detail());
  await userEvent.click(screen.getByRole("button", {name: "Reload details"}));
  expect(await screen.findByText("Completion checks")).toBeTruthy();
  response = new Response(null, {status: 503});
  view.rerender(<DurableTaskPanel {...SCOPE} revision={1} />);
  expect(await screen.findByText(/Last confirmed details are shown/)).toBeTruthy();
  response = new Response(null, {status: 404});
  view.rerender(<DurableTaskPanel {...SCOPE} revision={2} />);
  expect(await screen.findByText("Couldn’t load task details.")).toBeTruthy();
  expect(screen.queryByText("Completion checks")).toBeNull();
});

it("aborts stale account/fleet reads and ignores late replies", async () => {
  const pending = Promise.withResolvers<Response>();
  const network = vi.fn<typeof fetch>().mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce(page([summary()])).mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce(page([]));
  vi.stubGlobal("fetch", network);
  const view = render(<DurableTaskPanel {...SCOPE} subject={null} />);
  expect(network).not.toHaveBeenCalled();
  view.rerender(<DurableTaskPanel {...SCOPE} />);
  const listSignal = network.mock.calls[0]?.[1]?.signal;
  view.rerender(<DurableTaskPanel {...SCOPE} fleetId="other" />);
  expect(listSignal?.aborted).toBe(true);
  await waitFor(() => expect(network).toHaveBeenCalledTimes(3));
  const detailSignal = network.mock.calls[2]?.[1]?.signal;
  view.rerender(<DurableTaskPanel {...SCOPE} subject="other-owner" />);
  expect(detailSignal?.aborted).toBe(true);
  await act(async () => pending.resolve(page([summary(DURABLE_TASK_IDS[1])])));
  expect(screen.queryByText("PR #124 repair")).toBeNull();
});

it("shows the native target immediately and its wait after expanding, without another fetch", async () => {
  const value = detail();
  const target = {kind: "existing_pr" as const, repository: "a/b", number: 123, branch: "repair", head: "a".repeat(40), tree: "b".repeat(40), url: "https://github.com/a/b/pull/123"};
  const dependency = {active: true, head: target.head, updated_at: "2026-11-03T10:00:00Z", checks: [{id: 42, name: "check-42", app: "github-actions", status: "queued", conclusion: null}]};
  let saved = {...value, context: {...value.context, target}, dependency};
  let current = summary();
  let refreshFailed = false;
  const network = vi.fn<typeof fetch>().mockImplementation(async input => {
    if (isTaskList(input)) return page([current]);
    return refreshFailed ? new Response(null, {status: 503}) : Response.json(saved);
  });
  vi.stubGlobal("fetch", network);
  const view = render(<DurableTaskPanel {...SCOPE} />);
  const row = await screen.findByRole("button", {name: /PR #123 repair.*Waiting/});
  expect(row.getAttribute("aria-expanded")).toBe("false");
  await userEvent.click(row);
  const wait = await screen.findByText("Waiting for check-42 on aaaaaaa.");
  expect(wait.getAttribute("data-chat-loading")).toBe("true");
  expect(within(row).getByText("Waiting").getAttribute("data-chat-loading")).toBe("true");
  expect(within(screen.getByRole("region", {name: "Pull requests"})).getByRole("link").getAttribute("href")).toBe(target.url);
  expect(await screen.findByText("Completion checks")).toBeTruthy();
  expect(network).toHaveBeenCalledTimes(2);
  saved = {...saved, dependency: {...dependency, checks: []}};
  view.rerender(<DurableTaskPanel {...SCOPE} revision={1} />);
  expect(await screen.findByText(/Waiting for the fleet to confirm the checks/)).toBeTruthy();
  saved = {...saved, dependency: {...dependency, checks: [{...dependency.checks[0]!, name: ""}]}};
  view.rerender(<DurableTaskPanel {...SCOPE} revision={2} />);
  expect(await screen.findByText(/Waiting for recorded checks/)).toBeTruthy();
  refreshFailed = true;
  view.rerender(<DurableTaskPanel {...SCOPE} revision={3} />);
  const snapshot = await screen.findByText(/Last confirmed.*Waiting for recorded checks/);
  expect(snapshot.getAttribute("data-chat-loading")).not.toBe("true");
  expect(within(row).getByText("Waiting").getAttribute("data-chat-loading")).not.toBe("true");
  current = summary(DURABLE_TASK_IDS[0], "paused", 2);
  view.rerender(<DurableTaskPanel {...SCOPE} revision={4} />);
  const paused = await screen.findByRole("button", {name: /PR #123 repair.*Paused/});
  expect(paused.textContent).not.toContain("Waiting");
});

it("distinguishes paused and attention-needed work while retaining a confirmed recovery point", async () => {
  const tasks = [summary(DURABLE_TASK_IDS[0], "paused"), summary(DURABLE_TASK_IDS[1], "blocked")];
  const network = vi.fn<typeof fetch>().mockImplementation(async input => {
    const task = tasks.find(task => requestPath(input).endsWith(task.id));
    return task ? Response.json(detail(task, DURABLE_TASK_IDS[0])) : page(tasks);
  });
  vi.stubGlobal("fetch", network);
  render(<DurableTaskPanel {...SCOPE} />);
  const taskList = await screen.findByRole("region", {name: "Durable tasks"});
  const titles = within(taskList).getAllByRole("button", {name: /PR #\d+ repair/}).map(button => button.textContent);
  expect(titles).toEqual([expect.stringMatching(/PR #124 repair.*Blocked/), expect.stringMatching(/PR #123 repair.*Paused/)]);
  const paused = within(taskList).getByRole("button", {name: /PR #123 repair.*Paused/});
  await userEvent.click(paused);
  expect(await screen.findByText("Saved", {selector: "dd"})).toBeTruthy();
  expect(screen.queryByText("None saved")).toBeNull();
});


it("puts a blocked task’s next step and controls behind its single row", async () => {
  const task = summary(DURABLE_TASK_IDS[0], "blocked");
  const network = vi.fn<typeof fetch>().mockImplementation(async input => isTaskList(input) ? page([task]) : Response.json(detail(task)));
  vi.stubGlobal("fetch", network);
  render(<DurableTaskPanel {...SCOPE} />);
  const taskList = await screen.findByRole("region", {name: "Durable tasks"});
  const row = within(taskList).getByRole("button", {name: /PR #123 repair.*Blocked/});
  expect(row.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByText(/Check the conversation/)).toBeNull();
  expect(await within(taskList).findByRole("button", {name: "Resume"})).toBeTruthy();
  await userEvent.click(row);
  const details = within(screen.getByLabelText("PR #123 repair details"));
  expect(await details.findByText(/Check the conversation/)).toBeTruthy();
  expect(details.getByText("Completion checks")).toBeTruthy();
  expect(details.getByText("2", {selector: "dd"})).toBeTruthy();
  expect(details.getByText("None saved")).toBeTruthy();
  expect(row.parentElement?.parentElement?.querySelector('button[aria-label="Cancel"]')).toBeTruthy();
  await userEvent.click(details.getByText("Goal and checks"));
  expect(details.getByRole("button", {name: /^Edit completion check 1/})).toBeTruthy();
  expect(network).toHaveBeenCalledTimes(2);
});

it("keeps a multi-line goal out of the row and its full instructions in the disclosure", async () => {
  const task = summary(DURABLE_TASK_IDS[0], "waiting");
  const value = detail(task);
  const objective = "Check the builds on all supported platforms.\nPost the results in the release channel after the PR merges.";
  const saved = {...value, context: {...value.context, objective}};
  vi.stubGlobal("fetch", vi.fn<typeof fetch>().mockImplementation(async input => isTaskList(input) ? page([task]) : Response.json(saved)));
  render(<DurableTaskPanel {...SCOPE} />);
  const row = await screen.findByRole("button", {name: /PR #123 repair/});
  expect(row.textContent).not.toContain(objective);
  expect(row.getAttribute("aria-expanded")).toBe("false");
  await userEvent.click(row);
  await userEvent.click(await screen.findByText("Goal and checks"));
  expect(screen.getByRole("heading", {name: "Goal"}).nextElementSibling?.textContent).toBe(objective);
});

it("shows a blocked task’s recorded wait without repeating its title as a goal", async () => {
  const task = summary(DURABLE_TASK_IDS[0], "blocked");
  const value = detail(task);
  const dependency = {active: true, head: "a".repeat(40), updated_at: task.created_at, checks: []};
  const saved = {...value, context: {...value.context, objective: task.title}, dependency};
  vi.stubGlobal("fetch", vi.fn<typeof fetch>().mockImplementation(async input => isTaskList(input) ? page([task]) : Response.json(saved)));
  const view = render(<DurableTaskPanel {...SCOPE} />);
  const row = await screen.findByRole("button", {name: /PR #123 repair.*Blocked/});
  await userEvent.click(row);
  const wait = await screen.findByText("Waiting for the fleet to confirm the checks.");
  expect(wait.getAttribute("data-chat-loading")).not.toBe("true");
  expect(screen.queryByRole("heading", {name: "Goal"})).toBeNull();
  saved.dependency.active = false;
  view.rerender(<DurableTaskPanel {...SCOPE} revision={1} />);
  await screen.findByText(/Check the conversation/);
  expect(screen.queryByText(/Waiting for the fleet to confirm the checks/)).toBeNull();
  expect(screen.getAllByText(task.title)).toHaveLength(1);
});

it("keeps open work details usable when another queued task arrives before its detail", async () => {
  const second = Promise.withResolvers<Response>();
  let tasks = [summary()];
  const network = vi.fn<typeof fetch>().mockImplementation(async input => {
    const path = requestPath(input);
    if (isTaskList(input)) return page(tasks);
    return path.endsWith(DURABLE_TASK_IDS[1]) ? second.promise : Response.json(detail(tasks[0]!));
  });
  vi.stubGlobal("fetch", network);
  const turns: FleetTurn[] = [{id: "assessment", role: "assistant", actor: "fleet", text: "", reply: "", outcome: "", failureLabel: null, failureDetail: null,
    createdAt: new Date(), status: "processed", durableTaskActivity: {items: [{kind: "durable_task_decision_completed" as const, progress: {
      activity_id: DURABLE_TASK_IDS[0], durable_task_id: DURABLE_TASK_IDS[0], source_turn_id: null, operation: "goal" as const,
      phase: "recorded" as const, provider: null, model: null, completed: 1, total: 1}}]}}];
  const view = render(<DurableTaskPanel {...SCOPE} turns={turns} />);
  const first = await screen.findByRole("button", {name: /PR #123 repair/});
  await userEvent.click(first);
  expect(await screen.findByText("Last activity · Assessment recorded · goal progress")).toBeTruthy();
  tasks = [...tasks, summary(DURABLE_TASK_IDS[1], "ready")];
  view.rerender(<DurableTaskPanel {...SCOPE} turns={turns} revision={1} />);
  const queued = await screen.findByRole("button", {name: /PR #124 repair.*Queued/});
  expect(first.getAttribute("aria-expanded")).toBe("true");
  expect(queued.getAttribute("aria-expanded")).toBe("false");
  await userEvent.click(queued);
  expect(await within(screen.getByLabelText("PR #124 repair details")).findByText("Loading task details…")).toBeTruthy();
  await act(async () => second.resolve(Response.json(detail(tasks[1]!))));
  expect(await within(screen.getByLabelText("PR #124 repair details")).findByText("Completion checks")).toBeTruthy();
  expect(network).toHaveBeenCalledTimes(5);
});
