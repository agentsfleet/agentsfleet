import { fireEvent, render, screen, within } from "@testing-library/react";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { beforeEach, describe, it, expect, vi } from "vitest";

const analytics = vi.hoisted(() => ({
  trackNavigationClicked: vi.fn(),
  trackSignupStarted: vi.fn(),
}));
vi.mock("./analytics/posthog", () => analytics);

import App from "./App";
import { PUBLIC_ACCESS_URL } from "./config";

async function renderApp(initialRoute = "/agents") {
  const router = createMemoryRouter(
    [{ path: "*", element: <App /> }],
    { initialEntries: [initialRoute] }
  );
  render(<RouterProvider router={router} />);
  await screen.findByRole("main", {}, { timeout: LAZY_ROUTE_TIMEOUT_MS });
}

const APP_TEST_TIMEOUT_MS = 20_000;

// `findBy*` carries its OWN 1s timeout, independent of the describe-level
// timeout above. Every route below is a React.lazy chunk, so the assertion is
// racing a dynamic import: observed failures clocked 1367-1709ms on a loaded
// machine, all of them just past the 1s default rather than genuinely broken.
// The bound the tests mean is "the chunk eventually resolves", so it is stated
// explicitly instead of inherited.
const LAZY_ROUTE_TIMEOUT_MS = 10_000;

describe("App", { timeout: APP_TEST_TIMEOUT_MS }, () => {
  it("offers recovery from an unknown URL with a link to the homepage", async () => {
    await renderApp("/missing-page");
    await screen.findByRole("heading", { name: "This page isn’t here." }, { timeout: LAZY_ROUTE_TIMEOUT_MS });
    expect(screen.getByRole("link", { name: "Explore agents" })).toHaveAttribute("href", "/agents");
    expect(screen.getByRole("link", { name: "Back to home" })).toHaveAttribute("href", "/");
  });

  beforeEach(() => {
    analytics.trackNavigationClicked.mockReset();
    analytics.trackSignupStarted.mockReset();
  });

  it("renders the shared topbar, primary navigation, waitlist CTA, and footer chrome", async () => {
    await renderApp();

    expect(screen.getAllByText(/agentsfleet/i).length).toBeGreaterThanOrEqual(2);
    expect(screen.getByTestId("brand-mark")).not.toHaveAttribute("data-live");

    const nav = screen.getByRole("navigation", { name: /primary/i });
    expect(within(nav).getByRole("link", { name: "Costs" })).toHaveAttribute("href", "/#billing");
    expect(within(nav).getByRole("link", { name: /^Product$/i })).toHaveAttribute("href", "/#how-it-works");
    expect(within(nav).getByRole("link", { name: /docs/i })).toHaveAttribute(
      "href",
      "https://docs.agentsfleet.net",
    );

    const cta = screen.getByTestId("header-install-cta");
    expect(cta.tagName).toBe("A");
    expect(cta).not.toBeDisabled();
    expect(cta).toHaveAttribute("href", PUBLIC_ACCESS_URL);
    expect(cta).toHaveAttribute("target", "_blank");
    expect(cta).toHaveAttribute("rel", "noopener noreferrer");
    expect(cta.textContent).toContain("Try agentsfleet");

    expect(await screen.findByRole("contentinfo", {}, { timeout: LAZY_ROUTE_TIMEOUT_MS })).toBeInTheDocument();
  });

  it("records signup intent when clicking Try agentsfleet", async () => {
    await renderApp();
    fireEvent.click(screen.getByTestId("header-install-cta"));
    expect(analytics.trackSignupStarted).toHaveBeenCalledWith({
      source: "header_signup",
      surface: "header",
      mode: "humans",
    });
  });

  it("clicking the header docs link fires trackNavigationClicked with header_nav_docs source", async () => {
    await renderApp();
    const nav = screen.getByRole("navigation", { name: /primary/i });
    fireEvent.click(within(nav).getByRole("link", { name: /docs/i }));
    expect(analytics.trackNavigationClicked).toHaveBeenCalledWith({
      source: "header_nav_docs",
      surface: "header",
      target: "docs",
    });
  });

  it.each<{ path: string; heading?: RegExp }>([
    { path: "/agents" },
    { path: "/privacy", heading: /privacy policy/i },
    { path: "/terms", heading: /terms of service/i },
    // Exercises the lazy() factory for the gallery chunk so App.tsx stays 100% function-covered.
    { path: "/_design-system", heading: /design system gallery/i },
  ])("renders the lazy route at $path", async ({ path, heading }) => {
    await renderApp(path);
    expect(
      await screen.findByRole(
        "heading",
        heading ? { level: 1, name: heading } : { level: 1 },
        { timeout: LAZY_ROUTE_TIMEOUT_MS },
      ),
    ).toBeInTheDocument();
  });
});

it.each(["/fleets", "/pricing"])("renders not-found at %s", async (path) => {
  await renderApp(path);
  expect(await screen.findByRole("heading", { level: 1, name: "This page isn’t here." }, { timeout: LAZY_ROUTE_TIMEOUT_MS })).toBeInTheDocument();
});
