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

it("keeps waitlist links and attributes the next action", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  for (const signup of screen.getAllByRole("link", { name: "Sign up for early access" })) {
    expect(signup).toHaveAttribute("href", WAITLIST);
    expect(signup).toHaveAttribute("target", "_blank");
    expect(signup).toHaveAttribute("rel", "noopener noreferrer");
  }
  const hero = within(screen.getByRole("region", { name: "Close the tab. Stay in the loop." }));
  fireEvent.click(hero.getByRole("link", { name: "Sign up for early access" }));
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
  expect(screen.getByRole("link", { name: "FAQ" })).toHaveAttribute("href", "#what-is-a-fleet");
  expect(faqSchema?.mainEntity).toEqual(questions);
});

it("publishes the configured signup destination to agents and search engines", () => {
  const app = structuredData(WAITLIST)["@graph"].find((entry) => entry["@type"] === "SoftwareApplication");
  expect(app?.potentialAction).toEqual({
    "@type": "RegisterAction",
    name: "Sign up for early access",
    target: WAITLIST,
  });
});
