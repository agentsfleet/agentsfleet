import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { TaskRunProgress, type TaskRunProgressData } from "./TaskRunProgress";

afterEach(cleanup);

const empty: TaskRunProgressData = {running: false, stopped: false, content: [], activity: null, outcome: ""};

function activity(operation: string, phase: string) {
  return {items: [{kind: "durable_task_transfer_progress", progress: {
    activity_id: "019f0000-0000-7000-8000-000000000001", durable_task_id: null, source_turn_id: null,
    operation, phase, provider: null, model: null, completed: 1, total: 1,
  }}]};
}

it.each([
  ["Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress.", "Someone stopped the run."],
  ["Work is blocked because its run ended without a result: The summary was cut off. Resume the task to try again from its last saved progress.", "The summary was cut off."],
  ["Work is blocked because its run ended without a result: The summary was cut off Resume the task to try again from its last saved progress.", "The summary was cut off."],
  ["Work is blocked because its completion or recovery evidence could not be verified.", "The run ended before the goal could be confirmed."],
])("shows the plain stop reason from %s", (outcome, expected) => {
  render(<TaskRunProgress data={{...empty, stopped: true, outcome}} saved><button>Try again</button></TaskRunProgress>);
  expect(screen.getByText(expected)).toBeTruthy();
  expect(screen.getByText("Progress saved. You can try again from here.")).toBeTruthy();
  expect(screen.getByRole("button", {name: "Try again"})).toBeTruthy();
  expect(screen.getByText("Didn’t finish")).toBeTruthy();
});

it("shows the latest confirmed plan step, recorded failure count and active save", () => {
  const content: TaskRunProgressData["content"] = [
    {type: "text", text: "Started work"},
    {type: "tool-call", toolCallId: "plan", toolName: "update_plan", argsText: "", args: {plan: [
      {step: "Read requirements", status: "completed"}, {step: "Draft outreach", status: "in_progress"},
    ]}, result: {status: "succeeded"}},
    {type: "tool-call", toolCallId: "read", toolName: "file_read", argsText: "", args: {}, result: {status: "failed"}},
  ];
  render(<TaskRunProgress data={{...empty, running: true, content, activity: activity("capture", "uploading")}} />);
  expect(screen.getByText("Step 2 of 2")).toBeTruthy();
  expect(screen.getByText("Draft outreach")).toBeTruthy();
  expect(screen.getByText("1 of 2 steps done")).toBeTruthy();
  expect(screen.getByText("2 used · 1 didn’t work")).toBeTruthy();
  expect(screen.getByText("Saving progress")).toBeTruthy();
  expect(screen.getByText("Not run yet")).toBeTruthy();
});

it("distinguishes saved work and the goal check states using run evidence", () => {
  const view = render(<TaskRunProgress data={{...empty, running: true, activity: activity("goal", "starting")}} />);
  expect(screen.getByText("Progress not saved yet")).toBeTruthy();
  expect(screen.getByText("In progress")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, activity: activity("goal", "recorded")}} />);
  expect(screen.getByText("Recorded")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, activity: activity("goal", "unavailable")}} />);
  expect(screen.getByText("Didn’t finish")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, activity: activity("capture", "saved")}} state="done" />);
  expect(screen.getByText("Progress saved")).toBeTruthy();
  expect(screen.getByText("Passed")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, running: true, activity: activity("restore", "restored")}} />);
  expect(screen.getByText("Progress saved")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, running: true, activity: activity("capture", "failed")}} />);
  expect(screen.getByText("Progress not saved yet")).toBeTruthy();
});

it("reads recorded reply text when the outcome has no stop reason", () => {
  const view = render(<TaskRunProgress data={{...empty, stopped: true}} />);
  expect(screen.getByText("The run ended before the goal could be confirmed.")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, stopped: true, content: [
    {type: "text", text: "Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress."},
  ]}} />);
  expect(screen.getByText("Someone stopped the run.")).toBeTruthy();
});

it("reports an active or interrupted restore without losing the saved retry point", () => {
  const phases = (phase: string) => ({items: [
    ...activity("capture", "uploading").items, ...activity("restore", phase).items, ...activity("goal", "starting").items,
  ]});
  const view = render(<TaskRunProgress data={{...empty, running: true, activity: phases("restoring")}} saved />);
  expect(screen.getByText("Restoring saved progress")).toBeTruthy();
  expect(screen.queryByText("Saving progress")).toBeNull();
  view.rerender(<TaskRunProgress data={{...empty, stopped: true, activity: phases("failed")}} saved>
    <button>Try again</button>
  </TaskRunProgress>);
  expect(screen.getByText(/Restore interrupted/)).toBeTruthy();
  expect(screen.getByText(/You can try again from here/)).toBeTruthy();
  expect(screen.getByRole("button", {name: "Try again"})).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, running: true, activity: phases("restored")}} />);
  expect(screen.getByText("Progress saved")).toBeTruthy();
  view.rerender(<TaskRunProgress data={{...empty, running: true, activity: {items: [
    ...activity("restore", "failed").items, ...activity("capture", "preparing").items,
  ]}}} />);
  expect(screen.getByText("Saving progress")).toBeTruthy();
  expect(screen.queryByText(/Restore interrupted/)).toBeNull();
});

it("keeps inactive transfers separate from confirmed restore failures", () => {
  const view = render(<TaskRunProgress data={{...empty, activity: activity("restore", "failed")}} />);
  expect(screen.getByText("Restore interrupted")).toBeTruthy();
  for (const phase of ["preparing", "verifying", "restoring"]) {
    view.rerender(<TaskRunProgress data={{...empty, running: true, activity: activity("restore", phase)}} />);
    expect(screen.getByText("Restoring saved progress")).toBeTruthy();
    view.rerender(<TaskRunProgress data={{...empty, activity: activity("restore", phase)}} saved />);
    expect(screen.getByText("Progress saved")).toBeTruthy();
  }
});
