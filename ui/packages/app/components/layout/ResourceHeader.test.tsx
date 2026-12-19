import {afterEach, expect, it, vi} from "vitest";
import {cleanup, render, screen} from "@testing-library/react";
import {ResourceHeader} from "./ResourceHeader";

const route = vi.hoisted(() => ({pathname: "/settings/members"}));
vi.mock("next/navigation", () => ({usePathname: () => route.pathname}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => ({userId: "viewer"})}));
afterEach(cleanup);

it.each([
  ["/settings/members", "Team"], ["/w/workspace/settings/models", "Models"],
  ["/settings/billing", "Usage"], ["/w/workspace/secrets", "Secrets"], ["/w/workspace/integrations", "Apps & tools"],
  ["/settings/security", "Security"], ["/w/workspace/fleets/new", "New fleet"],
])("labels the current resource at %s", (pathname, label) => {
  route.pathname = pathname;
  render(<ResourceHeader />);
  expect(screen.getByText(label)).toBeTruthy();
});

it.each(["/w/workspace/fleets/selected", "/unknown"])("leaves the existing conversation or unknown chrome at %s", pathname => {
  route.pathname = pathname;
  const {container} = render(<ResourceHeader />);
  expect(container.textContent).toBe("");
});

it("pairs Usage with the decorative path and a New fleet navigation arrow", () => {
  route.pathname = "/settings/billing";
  const {container} = render(<ResourceHeader workspaceId="workspace" />);
  expect(container.querySelector('svg.star-map[aria-hidden="true"] path')).toBeTruthy();
  const shortcut = screen.getByRole("link", {name:"New fleet"});
  expect(shortcut.getAttribute("href")).toBe("/w/workspace/fleets/new");
  expect(shortcut.querySelector("svg .rail-signal")).toBeTruthy();
});
