import type { DurableTaskDetail } from "@/lib/api/tasks";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DURABLE_TASK_IDS, detail, summary } from "@/tests/helpers/task-reads";
import { DurableTaskPanel } from "./TaskPanel";
import { DurableTaskStatements } from "./TaskStatements";

vi.mock("@/lib/actions/fleet-approvals", () => ({listApprovalsAction: async () => ({ok: false, status: 503, error: "Unavailable"})}));
const TAG = `"${"a".repeat(64)}"`;
const TASK_PATH = `/live/v1/workspaces/workspace/fleets/fleet/durable_tasks/${DURABLE_TASK_IDS[0]}`;
const MINE = "Does PR 88's head pass the null-cart regression? 🦉";
type Call = {method: string; path: string; body?: unknown; headers?: HeadersInit};
let calls: Call[];
let patch: () => Response | Promise<Response>;
let generation: number;

beforeEach(() => {
  calls = []; generation = 1;
  patch = () => Response.json(detail(), {headers: {etag: TAG}});
  vi.stubGlobal("fetch", vi.fn(async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    calls.push({method, path, body: typeof init.body === "string" ? JSON.parse(init.body) : undefined, headers: init.headers});
    const task = summary();
    if (method === "PATCH") return patch();
    if (path.endsWith("/durable_tasks") || path.includes("/durable_tasks?")) return Response.json({items: [{...task, generation}], next_cursor: null});
    const read = detail({...task, generation});
    return Response.json(read, {headers: {etag: TAG}});
  }));
});
afterEach(() => {cleanup(); vi.unstubAllGlobals();});

async function openTask() {
  render(<DurableTaskPanel workspaceId="workspace" fleetId="fleet" subject="person" revision={0} />);
  fireEvent.click(await screen.findByRole("button", {name: /PR #123 repair/}));
  fireEvent.click(await screen.findByText("Goal and checks"));
  await waitFor(() => expect(screen.getByRole("button", {name: /^Edit completion check 1/})).toHaveProperty("disabled", false));
}
function edit(text: string) {
  fireEvent.click(screen.getByRole("button", {name: /^Edit completion check 1/}));
  fireEvent.change(screen.getByRole("textbox", {name: "Check 1"}), {target: {value: text}});
}

it("a stale statement edit reloads the task", async () => {
  patch = () => {generation = 2; return Response.json({user_message: "The task changed."}, {status: 412});};
  await openTask();
  const before = calls.filter(call => call.method === "GET").length;
  edit(MINE);
  fireEvent.keyDown(screen.getByRole("textbox", {name: "Check 1"}), {key: "Enter"});
  expect(await screen.findByText(/The task changed while you were editing its checks/)).toBeTruthy();
  const patches = calls.filter(call => call.method === "PATCH");
  expect(patches).toHaveLength(1);
  expect(patches[0]).toMatchObject({path: TASK_PATH, headers: expect.objectContaining({"If-Match": TAG})});
  expect(patches[0]?.body).toEqual({questions: [{id: "repair", question: MINE, criteria: detail().context.questions[0]?.question.criteria}], expected_generation: 1});
  await waitFor(() => expect(calls.filter(call => call.method === "GET" && call.path.endsWith("/durable_tasks")).length).toBeGreaterThan(1));
  await waitFor(() => expect(calls.filter(call => call.method === "GET").length).toBeGreaterThanOrEqual(before + 2));
  expect(screen.getByRole<HTMLTextAreaElement>("textbox", {name: "Check 1"}).value).toBe(MINE);
  fireEvent.blur(screen.getByRole("textbox"));
  expect(calls.filter(call => call.method === "PATCH")).toHaveLength(1);
  patch = () => Response.json(detail(), {headers: {etag: TAG}});
  await waitFor(() => expect(screen.getByRole("textbox", {name: "Check 1"})).toBeTruthy());
  fireEvent.keyDown(screen.getByRole("textbox", {name: "Check 1"}), {key: "Enter"});
  await waitFor(() => expect(calls.filter(call => call.method === "PATCH")).toHaveLength(2));
  await waitFor(() => expect(screen.queryByRole("textbox", {name: "Check 1"})).toBeNull());
  expect(calls.filter(call => call.method === "PATCH").map(call => (call.body as {expected_generation: number}).expected_generation)).toEqual([1, 2]);
});

it("keeps a draft mounted when new work grows and reorders the task preview", async () => {
  const initial = DURABLE_TASK_IDS.map(id => summary(id));
  const another = "019a42b0-0000-7000-8000-000000000126";
  let tasks = initial;
  const fetchTask = vi.mocked(fetch).mockImplementation(async path => {
    const task = tasks.find(item => typeof path === "string" && path.endsWith(item.id));
    return Response.json(task ? detail(task) : {items: tasks, next_cursor: null}, {headers: {etag: TAG}});
  });
  const panel = (revision: number) => <DurableTaskPanel workspaceId="workspace" fleetId="fleet" subject="person" revision={revision} />;
  const view = render(panel(0));
  fireEvent.click(await screen.findByRole("button", {name: /PR #125 repair/}));
  fireEvent.click(await screen.findByText("Goal and checks"));
  edit(MINE);
  const draft = screen.getByDisplayValue(MINE);
  tasks = [...initial, summary(another, "ready")];
  view.rerender(panel(1));
  const expand = await screen.findByRole("button", {name: "View all 4 tasks"});
  expect(screen.queryByDisplayValue(MINE)).toBe(draft);
  tasks = [...initial, summary(another, "blocked", 2)];
  view.rerender(panel(2));
  const blocked = await screen.findByRole("button", {name: /PR #126 repair.*Blocked/});
  expect(screen.getAllByRole("button", {name: /PR #/})[0]).toBe(blocked);
  expect(screen.queryByDisplayValue(MINE)).toBe(draft);
  fireEvent.click(expand);
  expect(screen.getAllByRole("button", {name: /PR #/})).toHaveLength(4);
  fireEvent.click(screen.getByRole("button", {name: "Show fewer tasks"}));
  expect(screen.getAllByRole("button", {name: /PR #/})).toHaveLength(3);
  tasks = initial;
  view.rerender(panel(3));
  await waitFor(() => expect(screen.queryByRole("button", {name: "View all 4 tasks"})).toBeNull());
  expect(screen.queryByDisplayValue(MINE)).toBe(draft);
  expect(fetchTask.mock.calls.some(([, init]) => init?.method === "PATCH")).toBe(false);
  tasks = tasks.filter(task => task.id !== DURABLE_TASK_IDS[2]);
  view.rerender(panel(4));
  await waitFor(() => expect(screen.queryByDisplayValue(MINE)).toBeNull());
  expect(screen.queryByRole("button", {name: /PR #125 repair/})).toBeNull();
});

describe("a task's completion statements", () => {
  const ready = {...detail(), etag: TAG};
  function statements(over: Partial<{detail: DurableTaskDetail; readOnly: boolean; enabled: boolean}> = {}) {
    const onChanged = vi.fn();
    const view = render(<DurableTaskStatements workspaceId="workspace" fleetId="fleet" detail={over.detail ?? ready} enabled={over.enabled ?? true}
      readOnly={over.readOnly ?? false} onChanged={onChanged} />);
    return {onChanged, view};
  }

  it("reopens the server-confirmed wording and version before a slower sidebar read returns", async () => {
    const [original] = ready.context.questions;
    if (!original) throw new Error("expected a completion check");
    const updated = {...original, question: {...original.question, instructions: MINE}};
    const saved = {...ready, context: {...ready.context, generation: 2, questions: [updated]}};
    const {onChanged} = statements();
    patch = () => Response.json(saved, {headers: {etag: TAG}});
    edit(MINE);
    fireEvent.keyDown(screen.getByRole("textbox"), {key: "Enter"});
    await waitFor(() => expect(onChanged).toHaveBeenCalledOnce());
    fireEvent.click(screen.getByRole("button", {name: `Edit completion check 1: ${MINE}`}));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox").value).toBe(MINE);
    fireEvent.change(screen.getByRole("textbox"), {target: {value: original.question.instructions}});
    fireEvent.keyDown(screen.getByRole("textbox"), {key: "Enter"});
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(2));
    expect(calls.filter(row => row.method === "PATCH").map(row => row.body)).toEqual([
      expect.objectContaining({expected_generation: 1}), expect.objectContaining({expected_generation: 2}),
    ]);
  });

  it("keeps the wording of a refused edit when its field loses focus, and sends nothing", async () => {
    patch = () => Response.json({user_message: "The task changed."}, {status: 412});
    const {onChanged} = statements();
    edit(MINE);
    fireEvent.keyDown(screen.getByRole("textbox"), {key: "Enter"});
    await waitFor(() => expect(onChanged).toHaveBeenCalledOnce());
    fireEvent.blur(screen.getByRole("textbox"));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox").value).toBe(MINE);
    expect(calls.filter(row => row.method === "PATCH")).toHaveLength(1);
  });

  it("reads each statement with what yes and no mean", () => {
    statements();
    const [statement] = detail().context.questions;
    expect(screen.getByText(`1. ${statement?.question.instructions}`)).toBeTruthy();
    expect(screen.getByText(statement?.question.criteria.true ?? "")).toBeTruthy();
    expect(screen.getByText(statement?.question.criteria.false ?? "")).toBeTruthy();
    expect(screen.queryByText(/setup v/)).toBeNull();
  });

  it.each([
    {name: "finished", over: {detail: {...ready, context: {...ready.context, state: "done" as const}}}},
    {name: "archived", over: {readOnly: true}},
  ])("offers no edit on a $name task", ({over}) => {
    statements(over);
    expect(screen.queryByRole("button", {name: /^Edit completion check 1/})).toBeNull();
  });

  it("waits for a confirmed read before editing, and saves no blank statement", () => {
    const {view} = statements({enabled: false});
    expect(screen.getByRole("button", {name: /^Edit completion check 1/})).toHaveProperty("disabled", true);
    view.rerender(<DurableTaskStatements workspaceId="workspace" fleetId="fleet" detail={ready} enabled readOnly={false} onChanged={vi.fn()} />);
    edit("   ");
    expect(document.activeElement).toBe(screen.getByRole("textbox", {name: "Check 1"}));
    expect(screen.queryByRole("button", {name: /Save checks|Discard edits/})).toBeNull();
    fireEvent.keyDown(screen.getByRole("textbox", {name: "Check 1"}), {key: "Escape"});
    expect(screen.queryByRole("textbox", {name: "Check 1"})).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", {name: /^Edit completion check 1/}));
    expect(calls).toEqual([]);
  });

  it("supports F2, multiline input and leaving an unchanged or empty check", () => {
    statements();
    const button = screen.getByRole("button", {name: /^Edit completion check 1/});
    fireEvent.keyDown(button, {key: "Space"});
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.keyDown(button, {key: "F2"});
    const field = screen.getByRole("textbox");
    fireEvent.keyDown(field, {key: "Enter", shiftKey: true});
    fireEvent.keyDown(field, {key: "Enter", isComposing: true});
    fireEvent.keyDown(field, {key: "Enter", keyCode: 229});
    expect(screen.getByRole("textbox")).toBe(field);
    fireEvent.blur(field);
    edit("  ");
    fireEvent.keyDown(screen.getByRole("textbox"), {key: "Enter"});
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(calls).toHaveLength(0);
  });

  it("preserves a draft while the task detail is refreshing", () => {
    const {view} = statements();
    edit(MINE);
    view.rerender(<DurableTaskStatements workspaceId="workspace" fleetId="fleet" detail={ready}
      enabled={false} readOnly={false} onChanged={vi.fn()} />);
    fireEvent.blur(screen.getByRole("textbox"));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox").value).toBe(MINE);
    expect(calls).toHaveLength(0);
  });

  it("rewords only the statement a person edited", async () => {
    const [first] = ready.context.questions;
    if (!first) throw new Error("the fixture task carries a statement");
    const second = {...first, name: "goal.green", question: {...first.question, instructions: "Are PR 88's checks green?"}};
    const {onChanged} = statements({detail: {...ready, context: {...ready.context, questions: [first, second]}}});
    fireEvent.click(screen.getByRole("button", {name: /^Edit completion check 2/}));
    fireEvent.change(screen.getByRole("textbox", {name: "Check 2"}), {target: {value: MINE}});
    fireEvent.keyDown(screen.getByRole("textbox", {name: "Check 2"}), {key: "Enter"});
    await waitFor(() => expect(onChanged).toHaveBeenCalledOnce());
    expect(document.activeElement).toBe(screen.getByRole("button", {name: /^Edit completion check 2/}));
    expect(calls.find(call => call.method === "PATCH")?.body).toEqual({questions: [
      {id: "repair", question: first.question.instructions, criteria: first.question.criteria},
      {id: "green", question: MINE, criteria: second.question.criteria},
    ], expected_generation: 1});
  });

  it("keeps the words when a confirmation cannot be read", async () => {
    patch = () => Response.json({wrong: true}, {headers: {etag: TAG}});
    statements();
    edit(MINE);
    fireEvent.keyDown(screen.getByRole("textbox", {name: "Check 1"}), {key: "Enter"});
    const message = await screen.findByText("Couldn’t confirm that the checks were saved. Your edits are still here.");
    const field = screen.getByRole("textbox");
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(field.getAttribute("aria-describedby")?.split(" ")).toContain(message.id);
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", {name: "Check 1"}).value).toBe(MINE);
  });

  it.each([
    [403, "You need permission to edit these checks."],
    [429, "The task reached a limit. The checks weren’t saved."],
    [503, "Couldn’t confirm that the checks were saved. Your edits are still here."],
  ])("keeps the words and says why a %i was refused", async (status, sentence) => {
    patch = () => new Response(null, {status});
    const {onChanged} = statements();
    edit(MINE);
    fireEvent.keyDown(screen.getByRole("textbox", {name: "Check 1"}), {key: "Enter"});
    expect(await screen.findByText(new RegExp(sentence.slice(0, 30)))).toBeTruthy();
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", {name: "Check 1"}).value).toBe(MINE);
    expect(onChanged).not.toHaveBeenCalled();
  });

  it("sends one edit for two submissions, and drops an answer that lands after it closed", async () => {
    const held = Promise.withResolvers<Response>();
    patch = () => held.promise;
    const {onChanged, view} = statements();
    edit(MINE);
    const field = screen.getByRole("textbox", {name: "Check 1"});
    fireEvent.keyDown(field, {key: "Enter"}); fireEvent.blur(field); fireEvent.keyDown(field, {key: "Escape"});
    expect(await screen.findByText("Saving checks…")).toBeTruthy();
    expect(calls.filter(call => call.method === "PATCH")).toHaveLength(1);
    view.unmount();
    await act(async () => held.resolve(Response.json(detail(), {headers: {etag: TAG}})));
    expect(onChanged).not.toHaveBeenCalled();
  });
});
