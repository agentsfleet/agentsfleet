import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const mocks = vi.hoisted(() => ({
  searchParams: new URLSearchParams(),
  auth: { isLoaded: true, isSignedIn: true as boolean | undefined },
  user: { primaryEmailAddress: { emailAddress: "indy@agentsfleet.net" } } as
    | { primaryEmailAddress?: { emailAddress: string } }
    | null,
  clerk: {
    loaded: true,
    oauthApplication: {
      buildConsentActionUrl: vi.fn(({ clientId }: { clientId: string }) =>
        `https://clerk.agentsfleet.net/oauth/authorize/consent?client_id=${clientId}&_clerk_session_id=sess_123`,
      ),
    },
  },
  consent: {
    data: undefined as
      | {
          oauthApplicationName: string;
          clientRegistration?: string;
          clientMetadataHost?: string | null;
          redirectDomain: string | null;
          scopes: { scope: string; description: string | null; requiresConsent: boolean }[];
        }
      | undefined,
    error: null as { message: string } | null,
    isLoading: false,
    isFetching: false,
  },
  device: {
    data: undefined as
      | {
          oauthApplicationName: string;
          status: "pending" | "approved" | "denied" | "consumed";
          scopes: { scope: string; description: string | null; requiresConsent: boolean }[];
        }
      | undefined,
    result: undefined as { object: "oauth_device_verification"; status: "approved" | "denied" } | undefined,
    error: null as { message: string } | null,
    isLoading: false,
    isSubmitting: false,
    lookup: vi.fn(),
    approve: vi.fn(),
    deny: vi.fn(),
    reset: vi.fn(),
  },
}));

vi.mock("next/navigation", () => ({
  useSearchParams: () => mocks.searchParams,
}));

vi.mock("@clerk/nextjs", () => ({
  useAuth: () => mocks.auth,
  useUser: () => ({ user: mocks.user }),
  useClerk: () => mocks.clerk,
  useOAuthConsent: () => mocks.consent,
  useOAuthDeviceVerification: () => mocks.device,
}));

import OAuthConsentPage from "@/app/oauth/consent/page";
import OAuthDevicePage from "@/app/oauth/device/page";

beforeEach(() => {
  mocks.searchParams = new URLSearchParams();
  mocks.auth = { isLoaded: true, isSignedIn: true };
  mocks.user = { primaryEmailAddress: { emailAddress: "indy@agentsfleet.net" } };
  mocks.clerk.loaded = true;
  mocks.clerk.oauthApplication.buildConsentActionUrl.mockClear();
  mocks.consent = { data: undefined, error: null, isLoading: false, isFetching: false };
  mocks.device = {
    data: undefined,
    result: undefined,
    error: null,
    isLoading: false,
    isSubmitting: false,
    lookup: vi.fn(),
    approve: vi.fn(),
    deny: vi.fn(),
    reset: vi.fn(),
  };
});

afterEach(() => {
  cleanup();
});

describe("oauth_facade_routes_render_and_handle_denial", () => {
  it("renders /oauth/consent on the agentsfleet facade with forwarded PKCE params and Allow/Deny buttons", () => {
    mocks.searchParams = new URLSearchParams([
      ["client_id", "Ky3rjdwV1MnwI7wU"],
      ["client_id", "duplicate-ignored"],
      ["redirect_uri", "http://127.0.0.1:43210/callback"],
      ["response_type", "code"],
      ["scope", "openid profile email"],
      ["state", "csrf-state-123"],
      ["code_challenge", "pkce-challenge"],
      ["code_challenge_method", "S256"],
      ["evil_param", "injected"],
    ]);
    mocks.consent.data = {
      oauthApplicationName: "agentsfleet CLI",
      redirectDomain: null,
      scopes: [
        { scope: "openid", description: "Verify your identity", requiresConsent: true },
        { scope: "email", description: "Read your email address", requiresConsent: true },
      ],
    };

    const { container } = render(<OAuthConsentPage />);
    expect(screen.getByText("Authorize agentsfleet CLI")).toBeTruthy();
    expect(screen.getByText("indy@agentsfleet.net")).toBeTruthy();
    expect(screen.getByText("openid")).toBeTruthy();
    expect(screen.getByText("email", {exact: true})).toBeTruthy();
    expect(screen.getByText("Verify your identity")).toBeTruthy();
    expect(screen.getByText("Access goes to a program on this computer.")).toBeTruthy();
    expect(screen.queryByText(/127\.0\.0\.1/)).toBeNull();

    const form = container.querySelector("form");
    expect(form?.getAttribute("method")).toBe("POST");
    expect(form?.getAttribute("action")).toContain("_clerk_session_id=sess_123");
    expect(form?.getAttribute("action")).not.toContain("accounts.dev/oauth");

    const hidden = Object.fromEntries(
      Array.from(container.querySelectorAll('input[type="hidden"]')).map((el) => [
        el.getAttribute("name"),
        el.getAttribute("value"),
      ]),
    );
    expect(hidden).toMatchObject({
      client_id: "Ky3rjdwV1MnwI7wU",
      redirect_uri: "http://127.0.0.1:43210/callback",
      state: "csrf-state-123",
      code_challenge: "pkce-challenge",
      code_challenge_method: "S256",
      scope: "openid email",
    });
    expect(hidden["evil_param"]).toBeUndefined();

    const allow = screen.getByRole("button", { name: "Allow" });
    const deny = screen.getByRole("button", { name: "Deny" });
    expect(allow.getAttribute("name")).toBe("consented");
    expect(allow.getAttribute("value")).toBe("true");
    expect(deny.getAttribute("name")).toBe("consented");
    expect(deny.getAttribute("value")).toBe("false");
  });

  it("refuses incomplete /oauth/consent requests cleanly without redirecting", () => {
    mocks.searchParams = new URLSearchParams({ client_id: "Ky3rjdwV1MnwI7wU" });
    const { rerender } = render(<OAuthConsentPage />);
    expect(screen.getByText("Authorization request incomplete")).toBeTruthy();

    mocks.searchParams = new URLSearchParams({ redirect_uri: "http://127.0.0.1:43210/callback" });
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Authorization request incomplete")).toBeTruthy();
  });

  it("consent names the app and where access goes", () => {
    mocks.searchParams = new URLSearchParams({ client_id: "client", redirect_uri: "https://example.org/complete" });
    mocks.consent.data = {
      oauthApplicationName: "Claude",
      clientRegistration: "metadata_document",
      clientMetadataHost: "claude.ai",
      redirectDomain: "example.org",
      scopes: ["fleet:read", "fleet:write"].map(scope => ({scope, description: "Vendor text", requiresConsent: true})),
    };
    const {rerender, container} = render(<OAuthConsentPage />);
    expect(screen.getByText("Identified by claude.ai")).toBeTruthy();
    expect(screen.getByText("Authorize Claude")).toBeTruthy();
    expect(screen.getByText("See your fleets and their conversations")).toBeTruthy();
    expect(screen.getByText("Send messages to your fleets as you. A fleet can act with the apps and secrets it already has")).toBeTruthy();
    expect(screen.getByText("Stay signed in until you disconnect")).toBeTruthy();
    expect(container.querySelector('input[name="scope"]')?.getAttribute("value")).toBe("fleet:read fleet:write");
    const unchecked = "This app chose its own name. We have not checked it.";
    mocks.consent.data.clientMetadataHost = null;
    rerender(<OAuthConsentPage />);
    expect(screen.getByText(unchecked)).toBeTruthy();
    mocks.consent.data.clientRegistration = "dynamic";
    rerender(<OAuthConsentPage />);
    expect(screen.getByText(unchecked)).toBeTruthy();
    mocks.consent.data.clientRegistration = "preregistered";
    rerender(<OAuthConsentPage />);
    expect(screen.queryByText(unchecked)).toBeNull();
    expect(screen.queryByText(/Identified by/)).toBeNull();
  });

  it("shows the destination and provider-supplied access for a remote application", () => {
    const parameters = {
      client_id: "docs-client",
      redirect_uri: "https://docs.example.test/complete",
    };
    mocks.searchParams = new URLSearchParams(parameters);
    mocks.consent.data = {
      oauthApplicationName: "Docs",
      redirectDomain: "docs.example.test",
      scopes: [
        { scope: "docs:read", description: "Read shared docs", requiresConsent: true },
        { scope: "docs:index", description: null, requiresConsent: true },
      ],
    };
    const {rerender} = render(<OAuthConsentPage />);
    expect(screen.getByText("Access goes to this address.")).toBeTruthy();
    expect(screen.getByText("docs.example.test")).toBeTruthy();
    expect(screen.getByText("docs:read")).toBeTruthy();
    expect(screen.getByText("Read shared docs")).toBeTruthy();
    expect(screen.getByText("docs:index").parentElement?.children).toHaveLength(1);

    mocks.consent.data.redirectDomain = null;
    rerender(<OAuthConsentPage />);
    expect(screen.getByText(parameters.redirect_uri)).toBeTruthy();

    mocks.searchParams = new URLSearchParams({...parameters, redirect_uri: "invalid"});
    mocks.consent.data.redirectDomain = "docs.example.test";
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("docs.example.test")).toBeTruthy();
  });

  it("covers /oauth/consent loading, signed-out, error, and fallback branches", () => {
    mocks.auth = { isLoaded: false, isSignedIn: false };
    const { rerender, container } = render(<OAuthConsentPage />);
    expect(container.querySelector("form")).toBeNull();

    mocks.auth = { isLoaded: true, isSignedIn: false };
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Sign in to continue")).toBeTruthy();

    mocks.auth = { isLoaded: true, isSignedIn: true };
    mocks.searchParams = new URLSearchParams({
      client_id: "Ky3rjdwV1MnwI7wU",
      redirect_uri: "http://127.0.0.1:43210/callback",
    });
    mocks.consent.error = { message: "Consent lookup failed" };
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Consent lookup failed")).toBeTruthy();

    mocks.consent.error = { message: "" };
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Failed to load OAuth consent details.")).toBeTruthy();

    mocks.consent.error = null;
    mocks.consent.isLoading = true;
    rerender(<OAuthConsentPage />);
    expect(container.querySelector("form")).toBeNull();

    mocks.consent.isLoading = false;
    mocks.user = null;
    mocks.consent.data = {
      oauthApplicationName: "",
      redirectDomain: "127.0.0.1",
      scopes: [],
    };
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Authorize Unknown app")).toBeTruthy();
    expect(screen.getByText("Continue only if you started this sign-in.")).toBeTruthy();
    expect(screen.queryByText("127.0.0.1")).toBeNull();
    expect(screen.getByText("openid")).toBeTruthy();
    expect(container.querySelector('input[name="scope"]')?.getAttribute("value")).toBe("openid");

    mocks.searchParams = new URLSearchParams({
      client_id: "Ky3rjdwV1MnwI7wU",
      redirect_uri: "http://127.0.0.1:43210/callback",
      scope: "openid profile",
    });
    rerender(<OAuthConsentPage />);
    expect(container.querySelector('input[name="scope"]')?.getAttribute("value")).toBe("openid profile");
    expect(screen.getByText("profile")).toBeTruthy();

    mocks.consent.data = {
      oauthApplicationName: "Custom CLI",
      redirectDomain: "127.0.0.1",
      scopes: [{ scope: "offline_access", description: null, requiresConsent: true }],
    };
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("offline_access")).toBeTruthy();

    mocks.clerk.oauthApplication.buildConsentActionUrl.mockReturnValueOnce("http://127.0.0.1:4000/consent");
    rerender(<OAuthConsentPage />);
    expect(container.querySelector("form")?.getAttribute("action")).toBe("http://127.0.0.1:4000/consent");
    mocks.clerk.oauthApplication.buildConsentActionUrl.mockReturnValueOnce("javascript:alert(1)");
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Invalid authorization consent target URL.")).toBeTruthy();
    mocks.clerk.oauthApplication.buildConsentActionUrl.mockReturnValueOnce("not a url");
    rerender(<OAuthConsentPage />);
    expect(screen.getByText("Invalid authorization consent target URL.")).toBeTruthy();
  });

  it("handles /oauth/device loading, signed-out, empty submit, lookup errors, and consumed reset", async () => {
    mocks.auth = { isLoaded: false, isSignedIn: false };
    const { rerender, container } = render(<OAuthDevicePage />);
    expect(container.querySelector("form")).toBeNull();

    mocks.auth = { isLoaded: true, isSignedIn: false };
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("Sign in to continue")).toBeTruthy();

    mocks.auth = { isLoaded: true, isSignedIn: true };
    mocks.device.isLoading = true;
    mocks.device.error = { message: "Upstream verification error" };
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("Upstream verification error")).toBeTruthy();
    expect(screen.getByText("Checking code…")).toBeTruthy();

    mocks.device.isLoading = false;
    mocks.device.error = { message: "" };
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("Verification failed.")).toBeTruthy();

    mocks.device.error = null;
    rerender(<OAuthDevicePage />);
    const form = container.querySelector("form");
    expect(form).not.toBeNull();
    fireEvent.submit(form!);
    expect(mocks.device.lookup).not.toHaveBeenCalled();

    mocks.device.lookup.mockRejectedValueOnce(new Error("Device code expired"));
    const input = screen.getByLabelText("Device code");
    fireEvent.change(input, { target: { value: "BAD-CODE" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));

    await waitFor(() => {
      expect(screen.getByText("Invalid or expired code")).toBeTruthy();
      expect(screen.getByText("Device code expired")).toBeTruthy();
    });

    mocks.device.lookup.mockRejectedValueOnce({ message: "Plain object failure" });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await waitFor(() => {
      expect(screen.getByText("Plain object failure")).toBeTruthy();
    });

    mocks.device.lookup.mockRejectedValueOnce(null);
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await waitFor(() => {
      expect(screen.getByText("That code was not recognized or has expired.")).toBeTruthy();
    });

    mocks.device.data = {
      oauthApplicationName: "agentsfleet CLI",
      status: "consumed",
      scopes: [],
    };
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("Code already used")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Enter another code" }));
    expect(mocks.device.reset).toHaveBeenCalledTimes(1);
  });

  it("approves, denies, and handles decision errors on /oauth/device", async () => {
    mocks.searchParams = new URLSearchParams({ user_code: "ABCD-EFGH" });
    mocks.user = null;
    mocks.device.lookup.mockResolvedValueOnce({
      oauthApplicationName: "",
      status: "pending",
      scopes: [{ scope: "openid", description: "Verify your identity", requiresConsent: true }],
    });
    mocks.device.data = {
      oauthApplicationName: "",
      status: "pending",
      scopes: ["openid", "profile", "email", "offline_access"].map(scope => ({scope, description: null, requiresConsent: true})),
    };

    const { rerender } = render(<OAuthDevicePage />);
    await waitFor(() => {
      expect(mocks.device.lookup).toHaveBeenCalledWith({ userCode: "ABCD-EFGH" });
    });
    expect(screen.getByText("Authorize Unknown app")).toBeTruthy();
    expect(screen.getByText("ABCD-EFGH").tagName).toBe("CODE");
    expect(screen.getByText("Make sure this matches the code in your terminal.")).toBeTruthy();
    expect(screen.getAllByRole("listitem").map(item => item.querySelector("code")?.textContent))
      .toEqual(["openid", "profile", "email", "offline_access"]);
    expect(screen.getByText("Stay signed in until you disconnect")).toBeTruthy();

    mocks.user = { primaryEmailAddress: { emailAddress: "indy@agentsfleet.net" } };
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("indy@agentsfleet.net")).toBeTruthy();

    mocks.device.approve.mockRejectedValueOnce(new Error(""));
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    await waitFor(() => {
      expect(screen.getByText("Could not approve this device sign-in.")).toBeTruthy();
    });

    mocks.device.deny.mockRejectedValueOnce(null);
    fireEvent.click(screen.getByRole("button", { name: "Deny" }));
    await waitFor(() => {
      expect(screen.getByText("Could not deny this device sign-in.")).toBeTruthy();
    });

    mocks.device.approve.mockResolvedValueOnce({ object: "oauth_device_verification", status: "approved" });
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    await waitFor(() => expect(mocks.device.approve).toHaveBeenCalledWith({ userCode: "ABCD-EFGH" }));

    mocks.device.deny.mockResolvedValueOnce({ object: "oauth_device_verification", status: "denied" });
    fireEvent.click(screen.getByRole("button", { name: "Deny" }));
    await waitFor(() => expect(mocks.device.deny).toHaveBeenCalledWith({ userCode: "ABCD-EFGH" }));

    mocks.device.isSubmitting = true;
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("Authorizing…")).toBeTruthy();
    mocks.device.isSubmitting = false;
    mocks.device.result = { object: "oauth_device_verification", status: "denied" };
    rerender(<OAuthDevicePage />);
    expect(screen.getByText("Authorization denied")).toBeTruthy();
    mocks.device.result = { object: "oauth_device_verification", status: "approved" };
    rerender(<OAuthDevicePage />);
    expect(document.activeElement).toBe(screen.getByRole("heading", {name: "Authorization granted"}));
    expect(screen.getByText("Return to your terminal to continue. You can close this tab.")).toBeTruthy();
  });

  it("ignores approval clicks when /oauth/device code is empty", () => {
    mocks.device.data = { oauthApplicationName: "agentsfleet CLI", status: "pending", scopes: [] };
    render(<OAuthDevicePage />);
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    expect(mocks.device.approve).not.toHaveBeenCalled();
  });
});
