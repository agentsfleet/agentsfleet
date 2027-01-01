import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { DurableTaskActivityTimeline } from "@/components/domain/tasks/TaskActivityTimeline";
import { DURABLE_TASK_IDS } from "./helpers/task-reads";
afterEach(cleanup);
const progress = {activity_id: DURABLE_TASK_IDS[0], durable_task_id: DURABLE_TASK_IDS[0], source_turn_id: null,
  operation: "capture", phase: "uploading", provider: null, model: null, completed: 1, total: 2};

it("shows only valid public activity and does not infer success from a stopped stream", async () => {
  const view = render(<DurableTaskActivityTimeline value={{items: []}} />);
  expect(screen.queryByRole("list")).toBeNull();
  view.rerender(<DurableTaskActivityTimeline value={{items: [{kind: "durable_task_transfer_progress", progress}]}} />);
  expect(screen.getByText("Technical details (1 entry)").closest("details")?.open).toBe(false);
  fireEvent.click(screen.getByText("Technical details (1 entry)"));
  expect(await screen.findByText("1 of 2 objects")).toBeTruthy();
  view.rerender(<DurableTaskActivityTimeline value={{items: [{kind: "durable_task_transfer_progress", progress: {...progress, total: null,
    bytes: {acknowledged: 1024, missing: 2048, reused: 4096}}}]}} />);
  expect(screen.queryByText("1 of 2 objects")).toBeNull();
  expect(screen.getByText(/1024 bytes acknowledged · 2048 known missing bytes · 4096 bytes reused/)).toBeTruthy();
  view.rerender(<DurableTaskActivityTimeline value={{items: [{kind: "durable_task_transfer_progress", progress: {...progress, phase: "saved"}}]}} />);
  expect(screen.getByText("Recovery point saved")).toBeTruthy();
  view.rerender(<DurableTaskActivityTimeline value={null} />);
  expect(screen.queryByRole("list")).toBeNull();
});
