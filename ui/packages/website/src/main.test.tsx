import { act, screen } from "@testing-library/react";
import { createRoot } from "react-dom/client";
import { createBrowserRouter } from "react-router-dom";
import { expect, it, vi } from "vitest";
import { initAnalytics } from "./analytics/posthog";

vi.mock("react-dom/client", { spy: true });
vi.mock("./analytics/posthog", { spy: true });
vi.mock("react-router-dom", async importOriginal => {
  const actual = await importOriginal<typeof import("react-router-dom")>();
  return { ...actual, createBrowserRouter: vi.fn(actual.createBrowserRouter) };
});

it("starts analytics and mounts the current browser route in the application root", async () => {
  const container = document.createElement("div");
  container.id = "root";
  document.body.append(container);
  window.history.replaceState(null, "", "/privacy");
  try {
    await act(async () => { await import("./main"); });
    const heading = await screen.findByRole("heading", { name: "Privacy Policy" }, { timeout: 10_000 });
    expect(container).toContainElement(heading);
    expect(initAnalytics).toHaveBeenCalledOnce();
  } finally {
    const root = vi.mocked(createRoot).mock.results.find(result => result.type === "return")?.value;
    act(() => root?.unmount());
    vi.mocked(createBrowserRouter).mock.results.find(result => result.type === "return")?.value.dispose();
    container.remove();
    window.history.replaceState(null, "", "/");
    vi.restoreAllMocks();
  }
}, 20_000);
