import { act, fireEvent, within } from "@testing-library/react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { initAnalytics } from "../analytics/posthog";
import { PUBLIC_ACCESS_URL } from "../config";
import Home from "../pages/Home";

vi.mock("react-dom/client", { spy: true });
vi.mock("../analytics/posthog", { spy: true });

type Visibility = Pick<IntersectionObserverEntry, "intersectionRatio"> & Partial<Pick<IntersectionObserverEntry, "target" | "isIntersecting">>;

class PictureObserver {
  static active?: PictureObserver;
  readonly observe = vi.fn();
  readonly disconnect = vi.fn();

  constructor(readonly notify: (entries: Visibility[]) => void) {
    PictureObserver.active = this;
  }
}

async function hydrateLanding() {
  const container = document.createElement("div");
  container.id = "root";
  container.innerHTML = renderToString(<Home waitlistUrl={PUBLIC_ACCESS_URL} />);
  document.body.append(container);
  const heading = container.querySelector("h1");
  await act(async () => { await import("./entry"); });
  expect(container.querySelector("h1")).toBe(heading);
  expect(initAnalytics).toHaveBeenCalledOnce();
  return container;
}

function unmountLanding() {
  const root = vi.mocked(hydrateRoot).mock.results.find(result => result.type === "return")?.value;
  act(() => root?.unmount());
  vi.mocked(hydrateRoot).mockClear();
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetModules();
  vi.clearAllMocks();
  PictureObserver.active = undefined;
  vi.stubGlobal("IntersectionObserver", PictureObserver);
  vi.spyOn(window, "matchMedia").mockReturnValue({ ...window.matchMedia(""), matches: false });
});

afterEach(() => {
  unmountLanding();
  document.body.replaceChildren();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each(["reduced motion", "no observer"])("keeps manual playback available with %s", async condition => {
  if (condition === "no observer") {
    Reflect.deleteProperty(window, "IntersectionObserver");
  } else {
    vi.spyOn(window, "matchMedia").mockReturnValue({ ...window.matchMedia(""), matches: true });
  }
  const container = await hydrateLanding();
  if (condition === "no observer") expect(PictureObserver.active).toBeUndefined();
  else act(() => PictureObserver.active!.notify([{ intersectionRatio: 1 }]));
  fireEvent.click(within(container).getByRole("button", { name: "Play" }));
  expect(within(container).getByText("Preparing 0.115")).toBeVisible();
});

async function advance() {
  await act(async () => { await vi.advanceTimersToNextTimerAsync(); });
}

it("starts in view and resumes with only the unplayed part of the frame left", async () => {
  const container = await hydrateLanding();
  const demo = within(within(container).getByRole("region", { name: "Release 0.115" }));
  const observer = PictureObserver.active!;
  expect(observer.observe).toHaveBeenCalledWith(container.querySelector(".chat-question"));
  act(() => observer.notify([{ intersectionRatio: 0.8 }]));
  expect(demo.getByRole("button", { name: "Play" })).toBeVisible();
  act(() => observer.notify([{ intersectionRatio: 1 }]));
  act(() => vi.advanceTimersByTime(900));
  fireEvent.click(demo.getByRole("button", { name: "Pause" }));
  act(() => vi.advanceTimersByTime(1500));
  expect(demo.getByText("Preparing 0.115")).toBeVisible();
  fireEvent.click(demo.getByRole("button", { name: "Resume" }));
  act(() => vi.advanceTimersByTime(300));
  expect(demo.getByRole("status")).toHaveTextContent("Checking the build");
  act(() => observer.notify([{ target: container.querySelector(".task-window")!, isIntersecting: true, intersectionRatio: 1 }]));
  expect(demo.getByRole("button", { name: "Pause" })).toBeVisible();
  act(() => observer.notify([{ target: container.querySelector(".task-window")!, isIntersecting: false, intersectionRatio: 0 }]));
  expect(demo.getByRole("button", { name: "Resume" })).toBeVisible();
  unmountLanding();
  expect(observer.disconnect).toHaveBeenCalled();
});

it("hands a failed production check back to Build and Test and waits for deployment", async () => {
  const container = await hydrateLanding();
  const demo = within(within(container).getByRole("region", { name: "Release 0.115" }));
  const agents = within(demo.getByRole("list", { name: "Agents coordinated by Guffy" }));
  expect(agents.getAllByRole("listitem")).toHaveLength(3);
  fireEvent.click(demo.getByRole("button", { name: "Play" }));
  for (const status of [
    "Checking the build", "Expected 0.115", "Rebuilding 0.115", "Fix pushed to GitHub",
    "Ready to deploy", "You deploy 0.115", "Checking production", "Exports healthy",
    "5 min later", "Export timed out", "Preparing a patch",
  ]) {
    await advance();
    expect(demo.getByRole("status")).toHaveTextContent(status);
    expect(demo.queryByRole("button", { name: /Deploy patch/ })).toBeNull();
  }
  expect(agents.getByText("Batching")).toBeVisible();
  expect(agents.getByText("Replaying")).toBeVisible();
  expect(agents.getByText("Timeout")).toBeVisible();
  await advance();
  await advance();
  await advance();
  act(() => vi.advanceTimersByTime(120_000));
  expect(demo.getByRole("status")).toHaveTextContent("Ready for your approval");
  expect(agents.getByText("CI passed")).toBeVisible();
  fireEvent.click(demo.getByRole("button", { name: /Deploy patch in demo/ }));
  expect(demo.getByText("You deployed the patch.")).toBeVisible();
  const check = demo.getByRole("button", { name: "Check again" });
  expect(check).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(check);
  expect(demo.getByRole("status")).toHaveTextContent("Checking production");
  await advance();
  expect(demo.getByRole("status")).toHaveTextContent("Exports recovered");
  await advance();
  expect(demo.getByRole("status")).toHaveTextContent("Next check in 5 min");
  expect(agents.getByText("Healthy")).toBeVisible();
  fireEvent.click(check);
  expect(demo.getByRole("status")).toHaveTextContent("Checking exports");
  await advance();
  expect(demo.getByText("Still healthy after 5 min.")).toBeVisible();
  expect(demo.getByRole("link", { name: "Try agentsfleet" })).toHaveAttribute("href", PUBLIC_ACCESS_URL);
  fireEvent.click(demo.getByRole("button", { name: "Replay" }));
  expect(demo.getByText("Preparing 0.115")).toBeVisible();
  expect(demo.queryByText("Still healthy after 5 min.")).toBeNull();
});

it("pauses on tab switches and motion preference changes without restarting autoplay", async () => {
  const listeners = new EventTarget();
  const motion = { ...window.matchMedia(""), matches: false,
    addEventListener: listeners.addEventListener.bind(listeners),
    removeEventListener: listeners.removeEventListener.bind(listeners) };
  vi.spyOn(window, "matchMedia").mockReturnValue(motion);
  const container = await hydrateLanding();
  const page = within(container);
  fireEvent.click(page.getByRole("link", { name: "Watch the demo" }));
  act(() => vi.advanceTimersByTime(1200));
  act(() => PictureObserver.active!.notify([{ intersectionRatio: 1 }]));
  expect(page.getByText("Checking the build")).toBeVisible();
  const hidden = vi.spyOn(document, "hidden", "get");
  hidden.mockReturnValue(false);
  fireEvent(document, new Event("visibilitychange"));
  hidden.mockReturnValue(true);
  fireEvent(document, new Event("visibilitychange"));
  fireEvent.click(page.getByRole("button", { name: "Resume" }));
  act(() => { listeners.dispatchEvent(new Event("change")); });
  expect(page.getByRole("button", { name: "Pause" })).toBeVisible();
  motion.matches = true;
  act(() => { listeners.dispatchEvent(new Event("change")); });
  expect(page.getByRole("button", { name: "Resume" })).toBeVisible();
});

it("only swaps artwork for animation sheets that actually loaded", async () => {
  const images: HTMLImageElement[] = [];
  vi.stubGlobal("Image", class {
    constructor() {
      const image = document.createElement("img");
      images.push(image);
      return image;
    }
  });
  const container = await hydrateLanding();
  const release = container.querySelector(".release");
  expect(release).not.toHaveClass("guffy-flight");
  expect(new Set(images.map(image => new URL(image.src).pathname))).toEqual(new Set(["/illustrations/guffy-flight.webp"]));
  fireEvent.click(within(container).getByRole("button", { name: "Play" }));
  expect(new Set(images.map(image => image.src)).size).toBe(4);
  images.reverse();
  fireEvent.load(images.find(img => img.src.endsWith("guffy-flight.webp"))!);
  fireEvent.error(images.find(img => img.src.endsWith("agent-watch-motion.webp"))!);
  expect(release).toHaveClass("guffy-flight");
  expect(release).not.toHaveClass("agent-watch-motion");

  const replay = within(container).getByRole("button", { name: "Replay Guffy’s flight" });
  const hero = within(container).getByRole("region", { name: /Close the tab/ });
  const scene = within(hero).getByRole("figure");
  Object.defineProperty(scene, "getAnimations", { value: undefined, configurable: true });
  fireEvent.click(replay);
  const animations = [{ currentTime: 4800, play: vi.fn() }, { currentTime: 1180, play: vi.fn() }];
  const getAnimations = vi.fn(() => animations);
  Object.defineProperty(scene, "getAnimations", { value: getAnimations });
  fireEvent.click(replay);
  expect(getAnimations).toHaveBeenCalledWith({ subtree: true });
  for (const animation of animations) {
    expect(animation.currentTime).toBe(0);
    expect(animation.play).toHaveBeenCalledOnce();
  }
});
