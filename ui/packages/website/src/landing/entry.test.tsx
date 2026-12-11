import { act, fireEvent, within } from "@testing-library/react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { initAnalytics } from "../analytics/posthog";
import { PUBLIC_ACCESS_URL } from "../config";
import Home from "../pages/Home";

vi.mock("react-dom/client", { spy: true });
vi.mock("../analytics/posthog", { spy: true });

type Visibility = Pick<IntersectionObserverEntry, "intersectionRatio">;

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

it("starts when the first message is fully visible, then supports pause and replay", async () => {
  const container = await hydrateLanding();
  const demo = within(container);
  const observer = PictureObserver.active!;
  expect(observer.observe).toHaveBeenCalledWith(container.querySelector(".chat-question"));
  act(() => observer.notify([{ intersectionRatio: 0.8 }]));
  expect(demo.getByRole("button", { name: "Play" })).toBeVisible();
  act(() => observer.notify([{ intersectionRatio: 1 }]));
  fireEvent.click(demo.getByRole("button", { name: "Pause" }));
  await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
  expect(demo.getByText("Preparing 0.115")).toBeVisible();
  fireEvent.click(demo.getByRole("button", { name: "Resume" }));

  for (const duration of [950, 1150, 1900, 1600, 1000, 1700, 1550, 1450, 2100]) {
    await act(async () => { await vi.advanceTimersByTimeAsync(duration); });
  }
  expect(demo.getByText("Production healthy · 0.115")).toBeVisible();
  expect(demo.getByRole("link", { name: "Sign up for early access" })).toHaveAttribute("href", PUBLIC_ACCESS_URL);
  fireEvent.click(demo.getByRole("button", { name: "Replay" }));
  expect(demo.getByText("Preparing 0.115")).toBeVisible();
  unmountLanding();
  expect(observer.disconnect).toHaveBeenCalled();
});

it("keeps manual playback running if the visibility observer fires later", async () => {
  const container = await hydrateLanding();
  fireEvent.click(within(container).getByRole("link", { name: "Watch Guffy work" }));
  await act(async () => { await vi.advanceTimersByTimeAsync(950); });
  act(() => PictureObserver.active!.notify([{ intersectionRatio: 1 }]));
  expect(within(container).getByText("Running release checks")).toBeVisible();
});

it.each(["reduced motion", "no observer"])("keeps manual playback available with %s", async condition => {
  if (condition === "no observer") {
    Reflect.deleteProperty(window, "IntersectionObserver");
  } else {
    vi.spyOn(window, "matchMedia").mockReturnValue({ ...window.matchMedia(""), matches: true });
  }
  const container = await hydrateLanding();
  expect(PictureObserver.active).toBeUndefined();
  fireEvent.click(within(container).getByRole("button", { name: "Play" }));
  expect(within(container).getByText("Preparing 0.115")).toBeVisible();
});
