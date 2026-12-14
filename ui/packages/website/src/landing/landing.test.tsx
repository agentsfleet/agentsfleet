import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { trackSignupStarted } from "../analytics/posthog";
import Home from "../pages/Home";
import { structuredData } from "./metadata";

vi.mock("../analytics/posthog", () => ({
  trackNavigationClicked: vi.fn(),
  trackSignupStarted: vi.fn(),
}));

const WAITLIST = "https://example.test/waitlist";

it("leads with the outcome and offers early access", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  const hero = within(screen.getByRole("region", { name: "Close the tab. Stay in the loop." }));
  expect(hero.getByText(/Your autonomous software factory/)).toBeInTheDocument();
  expect(hero.getAllByRole("link")).toHaveLength(2);
  expect(screen.getByRole("figure", { name: "A job and its reply through the workspace API" })).toBeInTheDocument();
  expect(hero.queryByRole("button", { name: "Copy this task" })).toBeNull();
});

it("switches the page and browser theme together", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  const root = document.documentElement;
  const theme = root.dataset.theme;
  const meta = document.createElement("meta");
  meta.name = "theme-color";
  document.head.append(meta);
  try {
    fireEvent.click(screen.getByRole("button", { name: "Switch to light theme" }));
    expect(meta.content).toBe("#e3eef3");
    expect(root.dataset.theme).toBe("light");
    fireEvent.click(screen.getByRole("button", { name: "Switch to dark theme" }));
    expect(meta.content).toBe("#08121f");
    expect(root.dataset.theme).toBe("dark");
  } finally {
    meta.remove();
    if (theme === undefined) delete root.dataset.theme;
    else root.dataset.theme = theme;
  }
});

it("selects and focuses the matching example for each integration", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  const integrations = within(screen.getByRole("navigation", { name: "Explore examples by integration" }));
  const scroll = vi.fn();
  Object.defineProperty(document.getElementById("works-with"), "scrollIntoView", { value: scroll });
  for (const [name, job] of [["GitHub", "pull-request"], ["Slack", "slack"], ["Linear", "issue"],
    ["Zoho Desk", "support"], ["Jira", "issue"]]) {
    scroll.mockClear();
    fireEvent.click(integrations.getByRole("button", { name }));
    expect(document.getElementById("pick-" + job)).toHaveFocus();
    expect(scroll).toHaveBeenCalledWith({ block: "start" });
    expect(document.getElementById("pick-" + job)).toBeChecked();
  }
});

it("keeps waitlist links and attributes the next action", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  for (const signup of screen.getAllByRole("link", { name: "Try agentsfleet" })) {
    expect(signup).toHaveAttribute("href", WAITLIST);
    expect(signup).toHaveAttribute("target", "_blank");
    expect(signup).toHaveAttribute("rel", "noopener noreferrer");
  }
  const hero = within(screen.getByRole("region", { name: "Close the tab. Stay in the loop." }));
  fireEvent.click(hero.getByRole("link", { name: "Try agentsfleet" }));
  expect(trackSignupStarted).toHaveBeenCalledWith({ source: "hero_signup", surface: "hero", mode: "humans" });
});

it("publishes the same FAQ answers in the page and its search metadata", () => {
  const { container } = render(<Home waitlistUrl={WAITLIST} />);
  const questions = Array.from(container.querySelectorAll(".question-list details"), (article) => ({
    "@type": "Question",
    name: article.querySelector("summary")?.textContent,
    acceptedAnswer: { "@type": "Answer", text: article.querySelector("p")?.textContent },
  }));
  const faqSchema = structuredData(WAITLIST)["@graph"].find((entry) => entry["@type"] === "FAQPage");
  expect(questions.map(item => item.name)).toContain("What is a fleet?");
  expect(screen.getByRole("link", { name: "FAQ" })).toHaveAttribute("href", "#pricing");
  expect(faqSchema?.mainEntity).toEqual(questions);
});

it("publishes the configured signup destination to agents and search engines", () => {
  const app = structuredData(WAITLIST)["@graph"].find((entry) => entry["@type"] === "SoftwareApplication");
  expect(app?.potentialAction).toEqual({
    "@type": "RegisterAction",
    name: "Try agentsfleet",
    target: WAITLIST,
  });
});
