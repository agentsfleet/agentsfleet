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

it("defines fleets and keeps the hero focused on joining the waitlist", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  const hero = within(screen.getByRole("region", { name: "Hand off a task. Come back to results." }));
  expect(hero.getByText(/AI agents for engineering teams/)).toBeInTheDocument();
  expect(hero.getAllByRole("link")).toHaveLength(2);
  expect(screen.getByRole("figure", { name: "A job and its reply through the workspace API" })).toBeInTheDocument();
  expect(hero.queryByRole("button", { name: "Copy this task" })).toBeNull();
});

it("keeps waitlist links and attributes the next action", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  for (const signup of screen.getAllByRole("link", { name: "Start your first agent" })) {
    expect(signup).toHaveAttribute("href", WAITLIST);
    expect(signup).toHaveAttribute("target", "_blank");
    expect(signup).toHaveAttribute("rel", "noopener noreferrer");
  }
  const hero = within(screen.getByRole("region", { name: "Hand off a task. Come back to results." }));
  fireEvent.click(hero.getByRole("link", { name: "Start your first agent" }));
  expect(trackSignupStarted).toHaveBeenCalledWith({ source: "hero_signup", surface: "hero", mode: "humans" });
});

it("publishes the same FAQ answers in the page and its search metadata", () => {
  const { container } = render(<Home waitlistUrl={WAITLIST} />);
  const questions = Array.from(container.querySelectorAll(".question-list details"), (article) => ({
    "@type": "Question",
    name: article.querySelector("summary")?.textContent,
    acceptedAnswer: { "@type": "Answer", text: article.querySelector("p")?.textContent },
  }));
  const faqSchema = structuredData["@graph"].find((entry) => entry["@type"] === "FAQPage");
  expect(questions.length).toBeGreaterThan(0);
  expect(faqSchema?.mainEntity).toEqual(questions);
});
