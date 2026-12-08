import { describe, expect, it } from "vitest";
import { render, within } from "@testing-library/react";
import { TaskRunList, type TaskRunRow } from "./TaskRunBlock";

type SampleRow = TaskRunRow & { text: string };

describe("TaskRunBlock", () => {
  it("TaskRunBlock labels each task's work", () => {
    const rows: SampleRow[] = [
      {
        id: "t-test-1",
        durableTaskId: "0190d5c2-7e1a-7000-8000-00000000b002",
        durableTaskTitle: "test-fixer",
        durableTaskState: "waiting",
        createdAt: new Date("2026-12-06T12:02:00Z"),
        text: "Published commit 2222222; waiting on ci/tests.",
      },
      {
        id: "t-chat-1",
        durableTaskId: null,
        durableTaskTitle: null,
        createdAt: new Date("2026-12-06T12:03:00Z"),
        text: "Both background tasks are moving.",
      },
      {
        id: "t-lint-1",
        durableTaskId: "0190d5c2-7e1a-7000-8000-00000000b001",
        durableTaskTitle: "lint-fixer",
        durableTaskState: "running",
        createdAt: new Date("2026-12-06T12:01:00Z"),
        text: "Fixed 9 of 14 lint errors; next src/api.",
      },
    ];

    const { container, getByText } = render(
      <TaskRunList rows={rows} renderRow={(row) => <p>{row.text}</p>} />,
    );

    const blocks = container.querySelectorAll('[data-testid="task-run-block"]');
    expect(blocks).toHaveLength(2);

    const [first, second] = Array.from(blocks) as [HTMLElement, HTMLElement];
    expect(within(first).getByTestId("task-run-title").textContent).toBe("lint-fixer");
    expect(within(first).getByTestId("task-run-state").textContent).toBe("In progress");
    expect(within(first).getByText("Fixed 9 of 14 lint errors; next src/api.")).toBeTruthy();

    expect(within(second).getByTestId("task-run-title").textContent).toBe("test-fixer");
    expect(within(second).getByTestId("task-run-state").textContent).toBe("Waiting");
    expect(within(second).getByText("Published commit 2222222; waiting on ci/tests.")).toBeTruthy();

    const chat = getByText("Both background tasks are moving.");
    expect(chat.closest('[data-testid="task-run-block"]')).toBeNull();
  });

  it("merges consecutive rows for the same task, preserves equal-timestamp order, and retains only a confirmed state", () => {
    const sharedInstant = new Date("2026-12-06T12:05:00Z");
    const rows: SampleRow[] = [
      {
        id: "t-lint-1",
        durableTaskId: "0190d5c2-7e1a-7000-8000-00000000b001",
        durableTaskTitle: "lint-fixer",
        durableTaskState: null,
        createdAt: sharedInstant,
        text: "Started lint pass.",
      },
      {
        id: "t-lint-2",
        durableTaskId: "0190d5c2-7e1a-7000-8000-00000000b001",
        durableTaskTitle: "lint-fixer",
        durableTaskState: "done",
        createdAt: sharedInstant,
        text: "Finished lint pass.",
      },
      {id: "t-lint-3", durableTaskId: "0190d5c2-7e1a-7000-8000-00000000b001", durableTaskTitle: "lint-fixer",
        durableTaskState: null, createdAt: sharedInstant, text: "Published the receipt."},
    ];

    const { container } = render(
      <TaskRunList rows={rows} renderRow={(row) => <p>{row.text}</p>} />,
    );

    const blocks = container.querySelectorAll('[data-testid="task-run-block"]');
    expect(blocks).toHaveLength(1);
    const [block] = Array.from(blocks) as [HTMLElement];
    expect(within(block).getByTestId("task-run-state").textContent).toBe("Done");
    const items = Array.from(block.querySelectorAll("p")).map((el) => el.textContent);
    expect(items).toEqual(["Started lint pass.", "Finished lint pass.", "Published the receipt."]);
  });
});
