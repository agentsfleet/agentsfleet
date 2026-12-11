import { test, expect } from "@playwright/test";

const WAITLIST = "https://accounts.agentsfleet.net/waitlist";
const REPO = "https://github.com/agentsfleet/agentsfleet";

test("the homepage links people to the waitlist, open source and real product sections", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  const nav = page.getByRole("navigation", { name: "Main navigation" });
  await nav.getByRole("link", { name: "How it works" }).click();
  await expect(page).toHaveURL(/\/#how-it-works$/);
  await expect(page.getByRole("heading", { name: "Release 0.115" })).toBeInViewport();
  await expect(nav.getByRole("link", { name: "Docs" })).toHaveAttribute("href", "https://docs.agentsfleet.net/");
  const contacts = page.getByRole("link", { name: /^(Start your first agent|Try agentsfleet|Sign up for early access)$/ });
  await expect(contacts).toHaveCount(4);
  for (const link of await contacts.all()) await expect(link).toHaveAttribute("href", WAITLIST);
  await expect(page.getByRole("link", { name: "Open source on GitHub" })).toHaveAttribute("href", REPO);
  const footer = page.getByRole("contentinfo");
  await footer.getByText("Resources", { exact: true }).click();
  await expect(footer.getByRole("link", { name: "Self-hosting guide" })).toHaveAttribute("href", REPO + "/blob/main/playbooks/SELF_HOST.md");
  await expect(footer.getByRole("link", { name: "Contribute" })).toHaveAttribute("href", REPO + "#contributing");
  await expect(footer.getByRole("link", { name: "MIT license" })).toHaveAttribute("href", REPO + "/blob/main/LICENSE");
});

test("the external agent guide is discoverable and links back to the connection diagram", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("link", { name: "How to send work through the API" }).click();
  await expect(page).toHaveURL(/\/agents\/?$/);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Connect another AI agent to your fleet");
  await expect(page.getByRole("link", { name: "llms-full.txt" })).toHaveAttribute("href", "/llms-full.txt");
  await expect(page.getByRole("link", { name: "API documentation" })).toHaveAttribute("href", "https://docs.agentsfleet.net/api-reference/introduction");
  await page.getByRole("link", { name: "Back to use cases" }).click();
  await expect(page).toHaveURL(/\/#works-with$/);
  await expect(page.getByRole("heading", { name: "What would you hand off?" })).toBeInViewport();
});
