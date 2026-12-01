import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { trackInteractionClicked, trackNavigationClicked, trackSignupStarted } from "../analytics/posthog";
import { RELEASE_WATCH_TASK } from "../lib/marketing-copy";
import Home from "../pages/Home";
import { structuredData } from "./metadata";

vi.mock("../analytics/posthog", () => ({
  trackInteractionClicked: vi.fn(),
  trackNavigationClicked: vi.fn(),
  trackSignupStarted: vi.fn(),
}));

const WAITLIST = "https://example.test/waitlist";

it("defines a fleet before showing a completed result and its source", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  expect(screen.getByText("A fleet is an AI agent for a recurring job.", { exact: true }).tagName).toBe("STRONG");
  const demo = within(screen.getByRole("figure", { name: "Release watch example" }));
  expect(demo.getByText("Pull request #5 merged")).toBeInTheDocument();
  expect(demo.getByText("GitHub · Read only")).toBeInTheDocument();
  expect(demo.getByText("Pull request merges")).toBeInTheDocument();
  const source = demo.getByRole("link", { name: "View pull request" });
  expect(source).toHaveAttribute("href", "https://github.com/agentsfleet/linkwarden/pull/5");
  fireEvent.click(source);
  expect(trackNavigationClicked).toHaveBeenCalledWith({ source: "release_watch_source", surface: "hero", target: "github" });
});

it("keeps the task and its approval behind a disclosure", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  const demo = within(screen.getByRole("figure", { name: "Release watch example" }));
  const disclosure = demo.getByText("How this ran");
  expect(disclosure.closest("details")).not.toHaveAttribute("open");
  fireEvent.click(disclosure);
  expect(disclosure.closest("details")).toHaveAttribute("open");
  expect(demo.getByText(/when a pull request merges in agentsfleet\/linkwarden/i)).toBeVisible();
  expect(demo.getByText(/approved read access/)).toBeVisible();
  expect(demo.getByRole("link", { name: "How to start a fleet" })).toHaveAttribute("href", "https://docs.agentsfleet.net/quickstart");
});

it("copies a task the visitor can use with their repository", async () => {
  const user = userEvent.setup();
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  render(<Home waitlistUrl={WAITLIST} />);
  await user.click(screen.getByRole("button", { name: "Copy this task" }));
  expect(write).toHaveBeenCalledWith(RELEASE_WATCH_TASK);
  expect(screen.getByRole("button", { name: "Copied" })).toBeVisible();
  expect(trackInteractionClicked).toHaveBeenCalledWith({ source: "release_watch_copy", surface: "hero", target: "release_watch" });
});

it("keeps waitlist links and attributes the next action", () => {
  render(<Home waitlistUrl={WAITLIST} />);
  for (const signup of screen.getAllByRole("link", { name: "Join waitlist" })) {
    expect(signup).toHaveAttribute("href", WAITLIST);
    expect(signup).toHaveAttribute("target", "_blank");
    expect(signup).toHaveAttribute("rel", "noopener noreferrer");
  }
  const hero = within(screen.getByRole("region", { name: "Give an agent a job it can keep doing." }));
  fireEvent.click(hero.getByRole("link", { name: "Join waitlist" }));
  expect(trackSignupStarted).toHaveBeenCalledWith({ source: "hero_signup", surface: "hero", mode: "humans" });
});

it("publishes the same FAQ answers in the page and its search metadata", () => {
  const { container } = render(<Home waitlistUrl={WAITLIST} />);
  const questions = Array.from(container.querySelectorAll("#faq article"), (article) => ({
    "@type": "Question",
    name: article.querySelector("h3")?.textContent,
    acceptedAnswer: { "@type": "Answer", text: article.querySelector("p")?.textContent },
  }));
  const faqSchema = structuredData["@graph"].find((entry) => entry["@type"] === "FAQPage");
  expect(questions.length).toBeGreaterThan(0);
  expect(faqSchema?.mainEntity).toEqual(questions);
});
