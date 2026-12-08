import { afterEach, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { DurableTaskActivityTimeline } from "./TaskActivityTimeline";

afterEach(cleanup);

it("renders expandable public progress and labels an interrupted ending honestly", () => {
  const progress = {activity_id: "019f0000-0000-7000-8000-000000000001", durable_task_id: null, source_turn_id: null,
    operation: "goal", phase: "starting", provider: "openai", model: "selected-model", completed: 0, total: null};
  const {container, rerender} = render(<DurableTaskActivityTimeline running={false}
    value={{items: [{kind: "durable_task_decision_started", progress}]}} />);
  expect(screen.getByText(/no confirmed completion recorded/)).toBeTruthy();
  expect(screen.getAllByText(/selected-model/u).length).toBeGreaterThan(0);
  expect(screen.queryByRole("button", {name: "Show all"})).toBeNull();
  rerender(<DurableTaskActivityTimeline running value={{items: []}} />);
  expect(container.textContent).toBe("");
});

it("expands a long recovery log in the same panel and collapses it again", () => {
  const activityId = "019f0000-0000-7000-8000-000000000001";
  const items = ["preparing", "scanning", "uploading", "verifying", "saved"].map(phase => ({
    kind: "durable_task_transfer_progress",
    progress: {activity_id: activityId, durable_task_id: null, source_turn_id: null,
      operation: "capture", phase, provider: null, model: null, completed: 1, total: 1,
      bytes: {acknowledged: 24, missing: 0, reused: 3}},
  }));
  const {rerender} = render(<DurableTaskActivityTimeline value={{items: items.slice(0, 1)}} running />);
  expect(screen.getAllByText("Preparing recovery files")).toHaveLength(1);
  rerender(<DurableTaskActivityTimeline value={{items: items.slice(0, 4)}} running />);
  expect(screen.getByText("1 more entry")).toBeTruthy();
  rerender(<DurableTaskActivityTimeline value={{items}} running />);
  expect(screen.getByText("2 more entries")).toBeTruthy();
  const activity = within(screen.getByRole("region", {name: "Task activity"}));
  expect(activity.getAllByRole("listitem")).toHaveLength(3);
  const toggle = activity.getByRole("button", {name: "Show all"});
  fireEvent.click(toggle);
  expect(activity.getAllByRole("listitem")).toHaveLength(5);
  expect(activity.getAllByText(/24 bytes acknowledged/)).toHaveLength(5);
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(activity.getByRole("button", {name: "Show less"}));
  expect(activity.getAllByRole("listitem")).toHaveLength(3);
});

it("shows the last observed operation to advance, even when another operation started later", () => {
  const capture = "019f0000-0000-7000-8000-000000000001";
  const restore = "019f0000-0000-7000-8000-000000000002";
  const items = [[capture, "capture", "preparing"], [restore, "restore", "restoring"], [capture, "capture", "saved"]]
    .map(([activity_id, operation, phase], sequence) => ({kind: "durable_task_transfer_progress",
      progress: {activity_id, operation, phase, sequence, durable_task_id: null, source_turn_id: null,
        provider: null, model: null, completed: 1, total: 1}}));
  render(<DurableTaskActivityTimeline value={{items}} running={false} />);
  expect(screen.queryByText(/no confirmed completion recorded/)).toBeNull();
  expect(screen.getAllByText("Recovery point saved")).toHaveLength(2);
});
