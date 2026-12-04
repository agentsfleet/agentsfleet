"use client";

import { useSyncExternalStore } from "react";

type SidebarListener = () => void;

const TABLET_NAV = "(48rem <= width < 64rem)";
const compactTablet = () => window.matchMedia(TABLET_NAV).matches;

export class ShellSidebarState {
  #collapsed: boolean | null = null;
  #listeners = new Set<SidebarListener>();

  readonly getSnapshot = (): boolean | null => this.#collapsed;
  readonly getServerSnapshot = (): null => null;

  readonly subscribe = (listener: SidebarListener): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  setCollapsed(next: boolean | null): void {
    if (next === this.#collapsed) return;
    this.#collapsed = next;
    for (const listener of this.#listeners) listener();
  }

  readonly toggle = (): void => {
    this.setCollapsed(!(this.#collapsed ?? compactTablet()));
  };

  reset(): void {
    this.setCollapsed(null);
  }
}

export const shellSidebarState = new ShellSidebarState();

export function useShellSidebar() {
  const preference = useSyncExternalStore(
    shellSidebarState.subscribe,
    shellSidebarState.getSnapshot,
    shellSidebarState.getServerSnapshot,
  );
  const tablet = useSyncExternalStore(subscribeTablet, compactTablet, viewportUnknown);
  // CSS supplies the same default width before hydration. An explicit choice wins on resize.
  const width = preference === null ? "w-14 summary:w-18 lg:w-55"
    : preference ? "w-14 summary:w-18" : "w-14 summary:w-18 md:w-55";
  return {collapsed: preference ?? tablet, width};
}

// Only the visible navigation owns private history requests. On a phone the
// dialog mounts its own history when opened.
const COMPACT_NAV = "(width < 48rem)";
function subscribeViewport(media: string, changed: () => void) {
  const query = window.matchMedia(media);
  query.addEventListener("change", changed);
  return () => query.removeEventListener("change", changed);
}
const subscribeTablet = (changed: SidebarListener) => subscribeViewport(TABLET_NAV, changed);
const subscribeDesktop = (changed: SidebarListener) => subscribeViewport(COMPACT_NAV, changed);
const desktopViewport = () => !window.matchMedia(COMPACT_NAV).matches;
const viewportUnknown = () => false;
export function useDesktopNavigationViewport(): boolean {
  return useSyncExternalStore(subscribeDesktop, desktopViewport, viewportUnknown);
}
