import { describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import { ShellSidebarState, shellSidebarState, useDesktopNavigationViewport, useShellSidebar } from "./shell-sidebar-state";

describe("shell sidebar state", () => {
  it("notifies every active island with the same collapse snapshot", () => {
    const state = new ShellSidebarState();
    const observed: (boolean | null)[] = [];
    const unsubscribe = state.subscribe(() => observed.push(state.getSnapshot()));

    expect(state.getServerSnapshot()).toBeNull();
    expect(state.getSnapshot()).toBeNull();
    state.toggle();
    state.toggle();
    unsubscribe();
    state.toggle();

    expect(observed).toEqual([true, false]);
    expect(state.getSnapshot()).toBe(true);
  });

  it("resets once and ignores idempotent writes", () => {
    const state = new ShellSidebarState();
    const listener = vi.fn();
    state.subscribe(listener);

    state.reset();
    expect(listener).not.toHaveBeenCalled();

    state.setCollapsed(true);
    state.setCollapsed(true);
    state.reset();
    state.reset();
    expect(listener).toHaveBeenCalledTimes(2);
    expect(state.getSnapshot()).toBeNull();
  });
});

it("defaults to a compact tablet rail and gives an explicit choice priority", () => {
  const base = window.matchMedia("all");
  const media = vi.spyOn(window, "matchMedia").mockImplementation(query => ({...base, matches: query === "(48rem <= width < 64rem)"}));
  const {result, unmount} = renderHook(useShellSidebar);
  try {
    expect(result.current).toEqual({collapsed: true, width: "w-14 summary:w-18 lg:w-55"});
    act(() => shellSidebarState.toggle());
    expect(result.current).toEqual({collapsed: false, width: "w-14 summary:w-18 md:w-55"});
    act(() => shellSidebarState.toggle());
    expect(result.current).toEqual({collapsed: true, width: "w-14 summary:w-18"});
  } finally {
    unmount();
    shellSidebarState.reset();
    media.mockRestore();
  }
});

it("waits for the client viewport before loading the desktop history", () => {
  function Viewport() {return <span>{String(useDesktopNavigationViewport())}</span>;}
  expect(renderToString(<Viewport />)).toContain("false");
});
