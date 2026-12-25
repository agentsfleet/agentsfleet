import { expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { rowToTurn } from "@/lib/streaming/fleet-stream-row";
import { readFleetActivity } from "@/lib/turns/fleet-activity";
import { SAVE_NOTICE_RESUMED_META } from "@/lib/turns/turn-save-notices";
import { saveActivityRow, TURN_REFUSAL, TURN_WARNING } from "@/tests/helpers/save-activity";
import { detail, summary } from "@/tests/helpers/task-reads";
import { mockStream, renderThread, threadElement, useFleetTurnStreamMock } from "@/tests/fleet-thread/harness";
import { convertTurn } from "../stream/useFleetTurnStream";

const TASK = "0199a801-1000-7000-8000-000000000011";
const OTHER_TASK = "0199a801-1000-7000-8000-000000000012";
const TASK_BASE_REFUSAL = {...TURN_REFUSAL, scope: "task_base", durable_task_id: TASK};
const TASK_INCREMENT_REFUSAL = {...TURN_REFUSAL, scope: "task_increment", durable_task_id: TASK,
  new_bytes: 1_610_612_736, ceiling_bytes: 1_073_741_824};
const TASK_BASE_WARNING = `Task “${TASK}”'s latest changes (18 GiB) are larger than one save can hold (16 GiB). It keeps working, but these changes won't survive a host failure until they shrink.`;
const TASK_INCREMENT_WARNING = `Task “${TASK}”'s latest changes (1.5 GiB) are larger than one save can hold (1 GiB). It keeps working, but these changes won't survive a host failure until they shrink.`;

it("shows the fleet or task whose latest changes exceed one save", () => {
  mockStream([
    rowToTurn(saveActivityRow(1, TURN_REFUSAL)),
    rowToTurn(saveActivityRow(2, TASK_BASE_REFUSAL)),
    rowToTurn(saveActivityRow(3, TASK_INCREMENT_REFUSAL)),
    rowToTurn(saveActivityRow(4, TURN_REFUSAL)),
  ]);
  renderThread();

  expect(screen.getAllByText(TURN_WARNING)).toHaveLength(1);
  expect(screen.getByText(TASK_BASE_WARNING)).toBeTruthy();
  expect(screen.getByText(TASK_INCREMENT_WARNING)).toBeTruthy();
});

it("collapses only the matching warning when saving resumes", () => {
  mockStream([
    rowToTurn(saveActivityRow(1, TURN_REFUSAL)),
    rowToTurn(saveActivityRow(2, TASK_BASE_REFUSAL)),
    rowToTurn(saveActivityRow(3, TASK_INCREMENT_REFUSAL)),
    rowToTurn(saveActivityRow(4, {kind: "save_resumed", scope: "task_base", durable_task_id: OTHER_TASK})),
    rowToTurn(saveActivityRow(5, {kind: "save_resumed", scope: "task_base", durable_task_id: TASK})),
    rowToTurn(saveActivityRow(6, TASK_BASE_REFUSAL)),
  ]);
  renderThread();

  const recovery = screen.getByRole("button", {name: "Saving again"});
  expect(recovery.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByText(TASK_BASE_WARNING)).toBeNull();
  expect(screen.getByText(TURN_WARNING).classList.contains("text-muted-foreground")).toBe(true);
  expect(screen.getByText(TURN_WARNING).closest("output")?.querySelector("svg")?.classList.contains("text-attention")).toBe(true);
  expect(screen.getByText(TASK_INCREMENT_WARNING)).toBeTruthy();
  fireEvent.click(recovery);
  expect(screen.getByText(TASK_BASE_WARNING).classList.contains("text-attention")).toBe(true);
});

it("keeps a one-byte excess visible when the human-readable sizes would round together", () => {
  mockStream([rowToTurn(saveActivityRow(1, {...TURN_REFUSAL, new_bytes: 1025, ceiling_bytes: 1024}))]);
  renderThread();
  expect(screen.getByText(/latest changes \(1,025 B\) are larger than one save can hold \(1 KiB\)/)).toBeTruthy();
});

it("uses a task name already read by the chat's work panel", async () => {
  const task = {...summary(TASK, "running"), title: "Validate the rollout"};
  vi.stubGlobal("fetch", vi.fn(async (url: string) =>
    Response.json(url.endsWith(TASK) ? detail(task) : {items: [task], next_cursor: null})));
  try {
    mockStream([rowToTurn(saveActivityRow(1, TASK_BASE_REFUSAL))]);
    renderThread();
    expect(await screen.findByText(TASK_BASE_WARNING.replace(TASK, "Validate the rollout"))).toBeTruthy();
    expect(screen.queryByText(TASK_BASE_WARNING)).toBeNull();
  } finally {
    vi.unstubAllGlobals();
  }
});

it("keeps an open notice during unrelated updates and shows a new streak after recovery", () => {
  const refusal = rowToTurn(saveActivityRow(1, TURN_REFUSAL));
  const resumed = rowToTurn(saveActivityRow(2, {kind: "save_resumed", scope: "turn"}));
  const newest = rowToTurn(saveActivityRow(3, {...TURN_REFUSAL, first_refused_at: "2026-11-30T06:31:00Z"}));
  mockStream([refusal]);
  const view = renderThread();
  const warning = screen.getByText(TURN_WARNING);
  mockStream([refusal, rowToTurn(saveActivityRow(2, {kind: "access_saved", service: "slack"}))]);
  view.rerender(threadElement());
  expect(screen.getByText(TURN_WARNING)).toBe(warning);
  mockStream([refusal, resumed, newest]);
  view.rerender(threadElement());
  expect(screen.getByRole("button", {name: "Saving again"})).toBeTruthy();
  expect(screen.getAllByText(TURN_WARNING)).toHaveLength(1);
});

it("orders refusal before its recovery when both history rows share a timestamp", () => {
  const refusal = rowToTurn(saveActivityRow(1, TURN_REFUSAL));
  const resumed = rowToTurn(saveActivityRow(2, {kind: "save_resumed", scope: "turn"}));
  mockStream([{...resumed, createdAt: refusal.createdAt}, refusal]);
  renderThread();

  expect(screen.getByRole("button", {name: "Saving again"})).toBeTruthy();
  expect(screen.queryByText(TURN_WARNING)).toBeNull();
});

it("keeps other activity visible if its presentation metadata carries a save marker", () => {
  const receipt = rowToTurn(saveActivityRow(1, {kind: "access_saved", service: "slack"}));
  const message = convertTurn(receipt);
  mockStream([receipt]);
  useFleetTurnStreamMock.mockReturnValue({...useFleetTurnStreamMock(), convertTurn: () => ({
    ...message,
    metadata: {custom: {...message.metadata?.custom, [SAVE_NOTICE_RESUMED_META]: true}},
  })});
  renderThread();

  expect(screen.getByText("Slack access saved")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Saving again"})).toBeNull();
});

it.each([
  {...TURN_REFUSAL, scope: "unknown"},
  {...TURN_REFUSAL, durable_task_id: TASK},
  {...TASK_BASE_REFUSAL, durable_task_id: undefined},
  {...TURN_REFUSAL, first_refused_at: null},
  {...TURN_REFUSAL, new_bytes: -1},
  {...TURN_REFUSAL, ceiling_bytes: 0},
  {kind: "save_resumed", scope: "task_increment", task_id: TASK},
])("ignores an invalid save receipt", activity => {
  expect(readFleetActivity(JSON.stringify(activity))).toBeNull();
});
