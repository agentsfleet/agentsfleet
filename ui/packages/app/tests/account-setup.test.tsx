import React from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Stub Clerk at the SDK boundary. The screen and useSessionRefresh run together.

const { reload, routerRefresh, useSession, sendAlert } = vi.hoisted(() => ({
  reload: vi.fn<() => Promise<unknown>>(),
  routerRefresh: vi.fn(),
  useSession: vi.fn(),
  sendAlert: vi.fn<() => Promise<"accepted" | "stop" | number>>(),
}));

vi.mock("@/lib/analytics/setup-alert", () => ({setupAlert: () => sendAlert}));
vi.mock("@clerk/nextjs", () => ({
  ClerkProvider: ({ children }: { children: React.ReactNode }) => children,
  SignIn: () => null,
  SignUp: () => null,
  useSession,
}));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: routerRefresh }),
}));

import {
  ACCOUNT_SETUP_SLOW_MS,
  ACCOUNT_SETUP_POLL_MS,
  ACCOUNT_SETUP_STEADY_POLL_MS,
  AccountSetup,
} from "@/app/(entry)/AccountSetup";

const PAGE_TITLE = "Setting up your workspace";
const WAITING_TITLE = "Creating your account";
const STALLED_TITLE = "This is taking longer than usual";

/** Lets the awaited token refresh settle before the router refresh is read. */
async function tick(ms: number): Promise<void> {
  await act(async () => vi.advanceTimersByTimeAsync(ms));
}

describe("AccountSetup", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.clearAllMocks();
    reload.mockResolvedValue({});
    sendAlert.mockResolvedValue("stop");
    useSession.mockReturnValue({ isLoaded: true, isSignedIn: true, session: { id: "onboarding", user: { id: "user_new", reload } } });
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("test_account_setup_mints_a_token_then_rereads_each_tick", async () => {
    render(<AccountSetup />);
    await tick(0);
    // At once, not after the first interval: a new account's webhook usually
    // lands within seconds of the redirect.
    expect(reload).toHaveBeenCalledTimes(1);
    expect(routerRefresh).toHaveBeenCalledTimes(1);

    await tick(ACCOUNT_SETUP_POLL_MS);
    expect(reload).toHaveBeenCalledTimes(2);
    expect(routerRefresh).toHaveBeenCalledTimes(2);
    expect(screen.queryByTestId("account-setup-retry")).toBeNull();
  });

  it("re-reads only after the fresh token: the entry page must see the new cookie", async () => {
    let settle: () => void = () => undefined;
    reload.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          settle = resolve;
        }),
    );
    render(<AccountSetup />);
    await tick(0);
    expect(reload).toHaveBeenCalledTimes(1);
    expect(routerRefresh).not.toHaveBeenCalled();

    await act(async () => settle());
    expect(routerRefresh).toHaveBeenCalledTimes(1);
  });

  it("does not queue page refreshes behind a slow Clerk renewal", async () => {
    const pending = Promise.withResolvers<void>();
    reload.mockReturnValueOnce(pending.promise);
    render(<AccountSetup />);
    await tick(18_500);
    expect(reload).toHaveBeenCalledTimes(1);
    expect(routerRefresh).not.toHaveBeenCalled();
    await act(async () => pending.resolve());
    expect(routerRefresh).toHaveBeenCalledTimes(1);
    await tick(ACCOUNT_SETUP_POLL_MS);
    expect(routerRefresh).toHaveBeenCalledTimes(2);
  });

  it("shows recovery even when Clerk never settles and ignores late completions after unmount", async () => {
    const pending = Promise.withResolvers<void>();
    reload.mockReturnValueOnce(pending.promise);
    const { unmount } = render(<AccountSetup />);
    await tick(ACCOUNT_SETUP_SLOW_MS);
    await tick(ACCOUNT_SETUP_STEADY_POLL_MS);
    expect(screen.getByRole("button", {name: "Check again"}).hasAttribute("disabled")).toBe(false);
    expect(reload).toHaveBeenCalledTimes(1);
    expect(routerRefresh).toHaveBeenCalledTimes(1);
    const restart = vi.spyOn(window.location, "reload").mockImplementation(() => undefined);
    fireEvent.click(screen.getByRole("button", {name: "Check again"}));
    expect(restart).toHaveBeenCalledOnce();
    restart.mockRestore();
    unmount();
    await act(async () => pending.resolve());
    expect(routerRefresh).toHaveBeenCalledTimes(1);
  });

  it("reports a delayed signup once and promises email only after the event is accepted", async () => {
    const reply = Promise.withResolvers<"accepted">();
    sendAlert.mockReturnValueOnce(reply.promise);
    render(<AccountSetup />);
    // Flush React after each completed transition, as a browser does.
    await tick(0);
    for (let second = 1; second < 90; second++) await tick(1000);
    expect(reload).toHaveBeenCalledTimes(13);
    expect(sendAlert).not.toHaveBeenCalled();
    await tick(1000);
    expect(screen.getByRole("link", {name: "Discord"}).getAttribute("href")).toBe("https://discord.gg/H9hH2nqQjh");
    expect(screen.queryByText(/alerted support/)).toBeNull();
    await tick(ACCOUNT_SETUP_STEADY_POLL_MS);
    expect(sendAlert).toHaveBeenCalledTimes(1);
    expect(routerRefresh).toHaveBeenCalledTimes(14);
    await act(async () => reply.resolve("accepted"));
    expect(screen.getByText("We’ve alerted support. We’ll email you when your workspace is ready.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: "Check again"}));
    await tick(ACCOUNT_SETUP_STEADY_POLL_MS);
    expect(sendAlert).toHaveBeenCalledTimes(1);
  });

  it("retries a lost receipt while setup continues and never claims a refused alert", async () => {
    sendAlert.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(60_000);
    render(<AccountSetup />);
    await tick(ACCOUNT_SETUP_SLOW_MS);
    await tick(2_000);
    expect(sendAlert).toHaveBeenCalledTimes(2);
    await tick(57_000);
    expect(sendAlert).toHaveBeenCalledTimes(2);
    await tick(3_000);
    expect(sendAlert).toHaveBeenCalledTimes(3);
    await tick(ACCOUNT_SETUP_STEADY_POLL_MS);
    expect(sendAlert).toHaveBeenCalledTimes(3);
    expect(screen.queryByText(/email you/)).toBeNull();
  });

  it("skips the alert if setup closes while the reporting code loads", async () => {
    const renewal = Promise.withResolvers<void>();
    reload.mockReturnValueOnce(renewal.promise);
    const {unmount} = render(<AccountSetup />);
    act(() => { vi.advanceTimersByTime(ACCOUNT_SETUP_SLOW_MS); });
    expect(screen.getByRole("button", {name: "Check again"})).toBeTruthy();
    unmount();
    await act(async () => renewal.resolve());
    await vi.dynamicImportSettled();
    expect(sendAlert).not.toHaveBeenCalled();
  });

  it("ignores a receipt for the previous account", async () => {
    const reply = Promise.withResolvers<"accepted">();
    sendAlert.mockReturnValueOnce(reply.promise);
    const {rerender} = render(<AccountSetup />);
    await tick(ACCOUNT_SETUP_SLOW_MS);
    useSession.mockReturnValue({isLoaded: true, isSignedIn: true, session: {id: "two", user: {id: "other", reload}}});
    rerender(<AccountSetup />);
    await act(async () => reply.resolve("accepted"));
    expect(screen.queryByText(/alerted support/)).toBeNull();
    expect(screen.getByRole("status").textContent).toBe(WAITING_TITLE);
  });

  it("keeps trying when a token mint fails: the next tick mints again", async () => {
    reload.mockRejectedValueOnce(new Error("offline"));
    render(<AccountSetup />);
    await tick(0);
    expect(reload).toHaveBeenCalledTimes(1);
    // A transient Clerk failure is not the end of the wait.
    expect(screen.queryByTestId("account-setup-retry")).toBeNull();

    await tick(ACCOUNT_SETUP_POLL_MS);
    expect(reload).toHaveBeenCalledTimes(2);
    expect(routerRefresh).toHaveBeenCalledTimes(2);
  });

  it("continues checking after a manual retry without resetting the 90 second deadline", async () => {
    render(<AccountSetup />);
    await tick(ACCOUNT_SETUP_SLOW_MS);
    const calls = reload.mock.calls.length;
    expect(screen.getByTestId("account-setup-retry")).toBeTruthy();

    // Fast polling slows down to the steady background pace rather than stopping dead.
    await tick(ACCOUNT_SETUP_POLL_MS * 5);
    expect(reload.mock.calls.length).toBe(calls);

    await tick(ACCOUNT_SETUP_STEADY_POLL_MS - ACCOUNT_SETUP_POLL_MS * 5);
    expect(reload.mock.calls.length).toBe(calls + 1);

    const manual = Promise.withResolvers<void>();
    reload.mockReturnValueOnce(manual.promise);
    fireEvent.click(screen.getByTestId("account-setup-retry"));
    expect(reload.mock.calls.length).toBe(calls + 2);
    expect(routerRefresh.mock.calls.length).toBe(calls + 1);
    await act(async () => manual.resolve());
    expect(routerRefresh.mock.calls.length).toBe(calls + 2);
    expect(screen.getByTestId("account-setup-retry")).toBeTruthy();
  });

  it("does not re-read for a token that lands after the screen has gone", async () => {
    let settle: () => void = () => undefined;
    reload.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          settle = resolve;
        }),
    );
    const { unmount } = render(<AccountSetup />);
    await tick(0);
    unmount();
    await act(async () => settle());
    expect(routerRefresh).not.toHaveBeenCalled();
  });

  it("stops minting once the entry page redirects it away", async () => {
    const { unmount } = render(<AccountSetup />);
    await tick(0);
    unmount();
    await tick(ACCOUNT_SETUP_POLL_MS * 5);
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("titles the page once and states what is happening in its own heading", async () => {
    render(<AccountSetup />);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(PAGE_TITLE);
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(WAITING_TITLE);

    await tick(ACCOUNT_SETUP_SLOW_MS);
    // The state changes; the page's title does not, and never repeats beneath it.
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(PAGE_TITLE);
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(STALLED_TITLE);
  });

  it("shows the standalone workspace scene only while account creation is pending", async () => {
    render(<AccountSetup />);
    const card = screen.getByRole("region", { name: PAGE_TITLE });
    expect(card.querySelector("[data-brand-mark]")).not.toBeNull();
    expect(card.querySelector('.setup-sky[aria-hidden="true"]')).not.toBeNull();
    expect(screen.getByRole("status").textContent).toBe(WAITING_TITLE);
    expect(screen.queryByRole("button")).toBeNull();
    await tick(ACCOUNT_SETUP_SLOW_MS);
    expect(card.querySelector(".setup-sky")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe(STALLED_TITLE);
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await tick(0);
    expect(card.querySelector(".setup-sky")).toBeNull();
  });
});
