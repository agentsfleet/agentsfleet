import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DurableTaskControls } from "@/components/domain/tasks/TaskControls";
import { controlDurableTask, type DurableTaskChange } from "@/lib/api/tasks";
import { detail, summary } from "./helpers/task-reads";
vi.mock("@/lib/api/tasks", async original => ({...await original<typeof import("@/lib/api/tasks")>(), controlDurableTask: vi.fn()}));
const change = vi.mocked(controlDurableTask);
const task = () => ({...detail(), etag: `"${"a".repeat(64)}"`});
const props = () => ({workspaceId: "w", fleetId: "f", detail: task(), enabled: true, onChanged: vi.fn()});
afterEach(cleanup);
beforeEach(() => change.mockReset());

it.each(["paused", "blocked"] as const)("serializes pause and resumes from %s after confirmed refresh", async state => {
  let finish!: (result: DurableTaskChange) => void;
  change.mockImplementationOnce(() => new Promise(resolve => {finish = resolve;}));
  const p = props();
  const view = render(<DurableTaskControls {...p} />);
  fireEvent.click(screen.getByRole("button", {name: "Pause"}));
  expect(screen.getByRole("status").textContent).toContain("Pause");
  fireEvent.click(screen.getByRole("button", {name: "Pause"}));
  view.rerender(<DurableTaskControls {...p} detail={{...p.detail}} />);
  expect(change).toHaveBeenCalledTimes(1);
  await act(async () => finish({kind: "confirmed", value: p.detail}));
  expect(p.onChanged).toHaveBeenCalledTimes(1);
  view.rerender(<DurableTaskControls {...p} detail={{...p.detail, context: {...p.detail.context, state}}} />);
  change.mockResolvedValueOnce({kind: "confirmed", value: p.detail});
  fireEvent.click(screen.getByRole("button", {name: "Resume"}));
  await act(async () => {});
  expect(change.mock.calls[1]?.[3]).toBe("ready");
});

it.each(["access", "changed", "limited", "invalid", "unconfirmed"] as const)("requires refresh after %s refusal", async reason => {
  change.mockResolvedValueOnce({kind: "failed", reason});
  const p = {...props(), detail: {...detail(summary(undefined, "paused")), etag: task().etag}};
  const view = render(<DurableTaskControls {...p} />);
  fireEvent.click(screen.getByRole("button", {name: "Cancel"}));
  expect(change.mock.calls[0]?.[3]).toBe("cancelled");
  await act(async () => {});
  expect(screen.getByRole("status").textContent).toBeTruthy();
  expect(screen.getByRole("status").classList.contains("text-error")).toBe(true);
  expect(screen.getByRole("button", {name: "Resume"})).toHaveProperty("disabled", true);
  fireEvent.click(screen.getByRole("button", {name: "Refresh progress"}));
  expect(p.onChanged).toHaveBeenCalledTimes(1);
  view.rerender(<DurableTaskControls {...p} detail={{...p.detail}} />);
  expect(screen.getByRole("button", {name: "Resume"})).toHaveProperty("disabled", false);
});

it("cancels owned mutations on unmount and hides controls for terminal work", async () => {
  let finish!: (result: DurableTaskChange) => void;
  change.mockImplementationOnce(() => new Promise(resolve => {finish = resolve;}));
  const p = props();
  const view = render(<DurableTaskControls {...p} />);
  fireEvent.click(screen.getByRole("button", {name: "Pause"}));
  const signal = change.mock.calls[0]![4];
  view.unmount();
  expect(signal.aborted).toBe(true);
  await act(async () => finish({kind: "confirmed", value: p.detail}));
  expect(p.onChanged).not.toHaveBeenCalled();
  for (const status of ["done", "cancelled"] as const) {
    const terminal = render(<DurableTaskControls {...p} detail={detail(summary(undefined, status))} />);
    expect(screen.queryByRole("button")).toBeNull();
    terminal.unmount();
  }
  render(<DurableTaskControls {...p} detail={detail()} enabled={false} />);
  expect(screen.getByRole("button", {name: "Pause"})).toHaveProperty("disabled", true);
  expect(screen.getByRole("button", {name: "Refresh progress"})).toBeTruthy();
});

it("admits only one control when two activations arrive before the disabled state renders", async () => {
  let finish!: (result: DurableTaskChange) => void;
  change.mockImplementationOnce(() => new Promise(resolve => {finish = resolve;}));
  const p = props();
  render(<DurableTaskControls {...p} />);
  const button = screen.getByRole("button", {name: "Pause"});
  act(() => {
    button.dispatchEvent(new MouseEvent("click", {bubbles: true}));
    button.dispatchEvent(new MouseEvent("click", {bubbles: true}));
  });
  expect(change).toHaveBeenCalledTimes(1);
  await act(async () => finish({kind: "confirmed", value: p.detail}));
  expect(p.onChanged).toHaveBeenCalledTimes(1);
});

it("returns keyboard focus to the task heading when confirmation replaces an action", async () => {
  const pending = Promise.withResolvers<DurableTaskChange>();
  change.mockReturnValueOnce(pending.promise);
  const p = props();
  render(<div><button data-task-heading="">Work details</button><DurableTaskControls {...p} /></div>);
  const pause = screen.getByRole("button", {name: "Pause"});
  pause.focus();
  fireEvent.click(pause);
  expect(pause.getAttribute("aria-disabled")).toBe("true");
  expect(document.activeElement).toBe(pause);
  await act(async () => pending.resolve({kind: "confirmed", value: p.detail}));
  expect(document.activeElement).toBe(screen.getByRole("button", {name: "Work details"}));
  expect(pause).toHaveProperty("disabled", true);
  fireEvent.click(pause);
  expect(change).toHaveBeenCalledOnce();
  expect(p.onChanged).toHaveBeenCalledOnce();
});
