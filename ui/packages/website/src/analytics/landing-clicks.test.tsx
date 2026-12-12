import { fireEvent, render, screen, within } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import posthog from "posthog-js";
import { PUBLIC_ACCESS_URL } from "../config";
import Home from "../pages/Home";
import Fleets from "../pages/Fleets";
import { GuideFooter } from "../components/SiteFooter";
import { bindStaticFooterLinks } from "./link-tracking";
import { flushAnalyticsForTests, resetAnalyticsForTests } from "./posthog";

vi.mock("posthog-js", () => ({ default: { init: vi.fn(), capture: vi.fn() } }));
const sdk = vi.mocked(posthog, true);
const NAVIGATION = "navigation_clicked";
const SIGNUP = "signup_started";
const FOOTER_LINKS = [
  { name: "Docs", source: "footer_docs", target: "docs" },
  { name: "Self-hosting guide", source: "footer_self_host", target: "self_host" },
  { name: "Source on GitHub", source: "footer_github", target: "github" },
  { name: "Join agentsfleet on Discord", source: "footer_discord", target: "discord" },
  { name: "Contribute", source: "footer_contributing", target: "contributing" },
  { name: "Privacy", source: "footer_privacy", target: "privacy" },
  { name: "Terms", source: "footer_terms", target: "terms" },
  { name: "llms.txt", source: "footer_llms", target: "llms" },
] as const;
function renderLanding() {
  render(<Home waitlistUrl={PUBLIC_ACCESS_URL} />);
}

async function expectEvent(event: string, props: Record<string, string | undefined>) {
  await flushAnalyticsForTests();
  expect(sdk.capture).toHaveBeenCalledTimes(1);
  expect(sdk.capture).toHaveBeenCalledWith(event, { ...props, path: "/" });
}

beforeEach(() => {
  resetAnalyticsForTests();
  sdk.init.mockReset();
  sdk.capture.mockReset();
  (globalThis as { __UZ_ANALYTICS_CONFIG__?: unknown }).__UZ_ANALYTICS_CONFIG__ = {
    enabled: true, key: ["phc", "synthetic", "fixture"].join("_"), host: "https://us.i.posthog.com",
  };
});
afterEach(() => {
  resetAnalyticsForTests();
  vi.restoreAllMocks();
  delete (globalThis as { __UZ_ANALYTICS_CONFIG__?: unknown }).__UZ_ANALYTICS_CONFIG__;
});

describe("website click attribution", () => {
  it.each([
    { name: /^How it works$/, event: NAVIGATION, source: "header_nav_product", target: "product" },
    { name: /^Security$/, event: NAVIGATION, source: "header_security", target: "security" },
    { name: /^Docs$/, event: NAVIGATION, source: "header_nav_docs", target: "docs" },
  ])("tracks $source from primary navigation", async ({ name, event, ...props }) => {
    renderLanding();
    fireEvent.click(within(screen.getByRole("navigation", { name: "Main navigation" })).getByRole("link", { name }));
    await expectEvent(event, { ...props, surface: "header" });
  });
  it.each(FOOTER_LINKS)("tracks $source from the footer", async ({ name, ...props }) => {
    renderLanding();
    const footer = within(screen.getByRole("contentinfo"));
    fireEvent.click(footer.getByText("Resources", { selector: "summary" }));
    fireEvent.click(footer.getByRole("link", { name }));
    await expectEvent(NAVIGATION, { ...props, surface: "footer" });
  });
  it.each([
    ["header_signup", "header"],
    ["hero_signup", "hero"],
    ["release_demo_signup", "release_demo"],
    ["closing_signup", "closing"],
  ])("attributes a Try agentsfleet click to %s exactly once", async (source, surface) => {
    renderLanding();
    const link = screen.getAllByRole("link", { name: "Try agentsfleet" })
      .find(element => element.dataset.source === source);
    expect(link).toHaveAttribute("href", PUBLIC_ACCESS_URL);
    if (!link) throw new Error("Missing signup link for " + source);
    fireEvent.click(link);
    await expectEvent(SIGNUP, { source, surface, mode: "humans" });
  });

  it.each([
    ["See the team work", "hero_demo", "hero", "release_demo"],
    ["FAQ", "header_faq", "header", "faq"],
    ["Read the security docs", "security_tools", "security", "tools"],
    ["Review access requests", "security_approvals", "security", "approvals"],
    ["Connect an app", "connections_connectors", "connections", "connectors"],
    ["Read about fleet memory", "connections_memory", "connections", "memory"],
    ["How to send work through the API", "connections_agent_guide", "connections", "agent_guide"],
  ])("distinguishes %s from signup intent", async (name, source, surface, target) => {
    renderLanding();
    fireEvent.click(screen.getByRole("link", { name }));
    await expectEvent(NAVIGATION, { source, surface, target });
  });

  it("keeps one signup handler on the static agent guide", async () => {
    const guide = document.createElement("div");
    guide.innerHTML = renderToStaticMarkup(<Fleets signup="https://example.org/access" />);
    bindStaticFooterLinks(guide);
    bindStaticFooterLinks(guide);
    const signup = within(guide).getByRole("link", { name: "Try agentsfleet" });
    expect(signup).toHaveAttribute("href", "https://example.org/access");
    fireEvent.click(signup);
    await expectEvent(SIGNUP, { source: "agent_guide_signup", surface: "agent_guide", mode: "humans" });
  });

  it("binds attributed footer links on server-rendered HTML once", async () => {
    const guide = document.createElement("div");
    guide.innerHTML = renderToStaticMarkup(<GuideFooter />);
    const footer = within(guide);
    const emptyTarget = footer.getByRole("link", { name: "API documentation" });
    emptyTarget.setAttribute("data-footer-target", "");
    bindStaticFooterLinks(guide);
    bindStaticFooterLinks(guide);
    expect(emptyTarget.onclick).toBeNull();
    expect(footer.getByRole("link", { name: "Created by @indykish" }).onclick).toBeNull();
    fireEvent.click(footer.getByRole("link", { name: "Join agentsfleet on Discord" }));
    await expectEvent(NAVIGATION, { source: "footer_discord", surface: "footer", target: "discord" });
  });
});
