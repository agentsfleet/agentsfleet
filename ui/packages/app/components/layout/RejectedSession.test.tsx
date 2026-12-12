import { StrictMode } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SessionRecovery } from "./RejectedSession";

const signOut = vi.fn<() => Promise<void>>();
const browser = { sessionId: "old", activeId: "old", isLoaded: true, providerFailed: false, signOut };

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.resetAllMocks();
});

it("signs out the stale browser session before returning to embedded sign-in", () => {
  signOut.mockResolvedValue(undefined);
  const view = render(<SessionRecovery {...browser} isLoaded={false} />);
  expect(signOut).not.toHaveBeenCalled();
  view.rerender(<StrictMode><SessionRecovery {...browser} /></StrictMode>);
  expect(signOut).toHaveBeenCalledExactlyOnceWith({ sessionId: "old", redirectUrl: "/sign-in" });
});

it("leaves a session opened in another tab alone and rechecks the page", () => {
  const reload = vi.spyOn(window.location, "reload").mockImplementation(() => {});
  render(<SessionRecovery {...browser} activeId="new" />);
  expect(reload).toHaveBeenCalledOnce();
  expect(signOut).not.toHaveBeenCalled();
});

it("goes straight to sign-in if the browser is already signed out", () => {
  const replace = vi.spyOn(window.location, "replace").mockImplementation(() => {});
  render(<SessionRecovery {...browser} activeId={undefined} />);
  expect(replace).toHaveBeenCalledWith("/sign-in");
  expect(signOut).not.toHaveBeenCalled();
});

it("offers a manual retry if sign-out fails without redirecting into a loop", async () => {
  let activeId: string | undefined = "old";
  signOut.mockImplementationOnce(async () => {
    activeId = undefined;
    throw new Error("response lost after sign-out");
  });
  const reload = vi.spyOn(window.location, "reload").mockImplementation(() => {});
  const replace = vi.spyOn(window.location, "replace").mockImplementation(() => {});
  const view = render(<SessionRecovery {...browser} activeId={activeId} />);
  expect((await screen.findByRole("alert")).textContent).toContain("Couldn’t sign out");
  expect(reload).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Reload page" }));
  expect(reload).toHaveBeenCalledOnce();
  view.unmount();
  render(<SessionRecovery {...browser} activeId={activeId} />);
  expect(replace).toHaveBeenCalledWith("/sign-in");
  expect(signOut).toHaveBeenCalledOnce();
});

it("offers a retry if the identity provider cannot start", () => {
  render(<SessionRecovery {...browser} providerFailed />);
  expect(screen.getByRole("alert").textContent).toContain("Couldn’t sign out");
  expect(signOut).not.toHaveBeenCalled();
});
