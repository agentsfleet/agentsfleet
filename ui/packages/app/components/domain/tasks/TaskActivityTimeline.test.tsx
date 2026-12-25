import { afterEach, expect, it } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import { DurableTaskActivityTimeline } from "./TaskActivityTimeline";

afterEach(cleanup);

const progress = {activity_id: "019f0000-0000-7000-8000-000000000001", durable_task_id: null, source_turn_id: null,
  operation: "capture", provider: null, model: null, completed: 1};

it("keeps the full history and copy control behind a closed disclosure", () => {
  const items = ["preparing", "scanning", "uploading", "verifying", "saved"].map((phase, index) => ({
    kind: "durable_task_transfer_progress", progress: {...progress, phase, total: index ? 1 : null,
      bytes: index ? {acknowledged: 24, missing: 0, reused: 3} : undefined},
  }));
  render(<DurableTaskActivityTimeline value={{items}} />);
  const activity = within(screen.getByRole("region", {name: "Task activity"}));
  const disclosure = activity.getByText("Technical details (5 entries)").closest("details");
  expect(disclosure?.open).toBe(false);
  if (!disclosure) throw new Error("Missing technical details");
  disclosure.open = true;
  expect(activity.getAllByRole("listitem")).toHaveLength(5);
  expect(activity.getAllByText("1 of 1 objects")).toHaveLength(4);
  expect(activity.getAllByText(/24 bytes acknowledged/)).toHaveLength(4);
  expect(activity.getByRole("button", {name: "Copy output"})).toBeTruthy();
  expect(activity.getByText("Recovery point saved")).toBeTruthy();
});

it("uses the singular entry label and omits an empty or invalid record", () => {
  const view = render(<DurableTaskActivityTimeline value={null} />);
  expect(screen.queryByRole("region")).toBeNull();
  view.rerender(<DurableTaskActivityTimeline value={{items: []}} />);
  expect(screen.queryByRole("region")).toBeNull();
  view.rerender(<DurableTaskActivityTimeline value={{items: [{kind: "durable_task_transfer_progress",
    progress: {...progress, phase: "uploading", total: null}}]}} />);
  expect(screen.getByText("Technical details (1 entry)")).toBeTruthy();
});
