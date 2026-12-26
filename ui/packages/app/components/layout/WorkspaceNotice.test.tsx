import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { NOTICE_MS } from "./use-notice-timer";
import { WorkspaceNotice, useWorkspaceNotice } from "./WorkspaceNotice";

function Harness() {
  const { notice, showNotice } = useWorkspaceNotice();
  return (
    <>
      <button type="button" onClick={() => showNotice("info", "Saved workspace")}>
        Show info
      </button>
      <button type="button" onClick={() => showNotice("destructive", "Could not save workspace")}>
        Show error
      </button>
      <WorkspaceNotice notice={notice} />
    </>
  );
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("auto-dismisses info notices after NOTICE_MS and pauses while hovered", async () => {
  render(<Harness />);
  fireEvent.click(screen.getByText("Show info"));
  const toast = screen.getByTestId("workspace-toast");
  expect(toast.getAttribute("aria-hidden")).toBe("false");
  await act(async () => vi.advanceTimersByTime(NOTICE_MS - 1_000));
  fireEvent.mouseEnter(toast);
  await act(async () => vi.advanceTimersByTime(60_000));
  expect(toast.getAttribute("aria-hidden")).toBe("false");
  fireEvent.mouseLeave(toast);
  await act(async () => vi.advanceTimersByTime(999));
  expect(toast.getAttribute("aria-hidden")).toBe("false");
  await act(async () => vi.advanceTimersByTime(1));
  expect(toast.getAttribute("aria-hidden")).toBe("true");
});

it("persists destructive error notices until explicitly dismissed and still auto-dismisses the next info notice", async () => {
  render(<Harness />);
  fireEvent.click(screen.getByText("Show error"));
  const toast = screen.getByTestId("workspace-toast");
  expect(toast.getAttribute("aria-hidden")).toBe("false");
  await act(async () => vi.advanceTimersByTime(NOTICE_MS * 3));
  expect(toast.getAttribute("aria-hidden")).toBe("false");
  const dismissButton = screen.getByRole("button", { name: "Dismiss notification" });
  fireEvent.mouseEnter(toast);
  fireEvent.focus(dismissButton);
  fireEvent.click(dismissButton);
  expect(toast.getAttribute("aria-hidden")).toBe("true");
  fireEvent.click(screen.getByText("Show info"));
  expect(toast.getAttribute("aria-hidden")).toBe("false");
  await act(async () => vi.advanceTimersByTime(NOTICE_MS));
  expect(toast.getAttribute("aria-hidden")).toBe("true");
});
