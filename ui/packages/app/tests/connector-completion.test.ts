import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { connectorReturnPath, connectorFailureCopy } from "@/lib/connectors/completion";
import CompletionPage from "../app/connectors/complete/page";

afterEach(cleanup);

describe("connector recovery hints", () => {
  it.each(["//evil.example", "https://evil.example", "/w/ws_1/integrations", "/settings/apps?code=private", "/settings/apps#fragment", undefined])("refuses an unsafe return path: %s", value => {
    expect(connectorReturnPath(value)).toBeNull();
  });
  it("refuses a repeated return path", () => {
    expect(connectorReturnPath(["/settings/apps", "/settings/apps"])).toBeNull();
  });
  it("retains only the organization apps settings path", () => {
    expect(connectorReturnPath("/settings/apps")).toBe("/settings/apps");
  });
  it("uses generic recovery copy for unknown or repeated reasons", () => {
    for (const reason of ["private-vendor-detail", "constructor", ["denied", "session"], undefined]) {
      expect(connectorFailureCopy(reason)).toEqual({
        title: "Couldn’t confirm the connection",
        description: "Check the app’s status in Apps & tools. If it’s disconnected, start a new connection.",
      });
    }
  });

  it.each([
    ["denied", "App access wasn’t granted", "To connect the app, start again from Apps & tools and approve access when prompted."],
    ["session", "Sign in to connect the app", "Your session ended. Sign in again, then start a new connection in Apps & tools."],
    ["expired", "Connection link is no longer valid", "Start a new connection from Apps & tools to get a fresh link."],
    ["private-vendor-detail", "Couldn’t confirm the connection", "Check the app’s status in Apps & tools. If it’s disconnected, start a new connection."],
  ])("shows the next step for %s and returns to Apps & tools", async (reason, title, nextStep) => {
    render(await CompletionPage({ searchParams: Promise.resolve({ reason, return_to: "/settings/apps" }) }));
    const recovery = within(screen.getByRole("main", { name: title }));
    expect(recovery.getByRole("heading", { level: 1, name: title })).toBeTruthy();
    expect(recovery.getByText(nextStep)).toBeTruthy();
    expect(recovery.getByRole("link", { name: "Back to Apps & tools" }).getAttribute("href")).toBe("/settings/apps");
    expect(screen.queryByText("private-vendor-detail")).toBeNull();
  });

  it.each([undefined, "https://evil.example"])("falls back to the dashboard for %s", async return_to => {
    render(await CompletionPage({ searchParams: Promise.resolve({ return_to }) }));
    expect(screen.getByRole("link", { name: "Back to dashboard" }).getAttribute("href"))
      .toBe("/");
  });
});
