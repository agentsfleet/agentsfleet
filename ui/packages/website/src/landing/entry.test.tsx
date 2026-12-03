import { act } from "@testing-library/react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { initAnalytics } from "../analytics/posthog";
import { PUBLIC_ACCESS_URL } from "../config";
import Home from "../pages/Home";

vi.mock("react-dom/client", { spy: true });
vi.mock("../analytics/posthog", { spy: true });

type Visibility = Pick<IntersectionObserverEntry, "target" | "isIntersecting">;

class PictureObserver {
  static active?: PictureObserver;
  readonly observe = vi.fn();
  readonly unobserve = vi.fn();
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
  vi.resetModules();
  vi.clearAllMocks();
  PictureObserver.active = undefined;
  vi.stubGlobal("IntersectionObserver", PictureObserver);
});

afterEach(() => {
  unmountLanding();
  document.body.replaceChildren();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("hydrates existing copy and animates an illustration only when it enters view", async () => {
  const container = await hydrateLanding();
  const observer = PictureObserver.active;
  if (!observer) throw new Error("The landing page did not observe its illustrations");
  const pictures = [...container.querySelectorAll(".hero-art, .audience-art, .exchange")];
  expect(pictures).toHaveLength(3);
  expect(observer.observe.mock.calls).toEqual(pictures.map(picture => [picture]));
  observer.notify([
    { target: pictures[0], isIntersecting: false },
    { target: pictures[1], isIntersecting: true },
  ]);
  expect(pictures[0]).not.toHaveClass("in-view");
  expect(pictures[1]).toHaveClass("in-view");
  expect(observer.unobserve.mock.calls).toEqual([[pictures[1]]]);
  unmountLanding();
  expect(observer.disconnect).toHaveBeenCalledOnce();
});

it.each(["reduced motion", "no observer"])("keeps the server illustrations still with %s", async condition => {
  if (condition === "no observer") {
    Reflect.deleteProperty(window, "IntersectionObserver");
  } else {
    vi.spyOn(window, "matchMedia").mockReturnValue({ ...window.matchMedia(""), matches: false });
  }
  const container = await hydrateLanding();
  expect(PictureObserver.active).toBeUndefined();
  expect(container.querySelector(".in-view")).toBeNull();
});
