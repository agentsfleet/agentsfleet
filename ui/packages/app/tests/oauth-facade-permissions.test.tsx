import React from "react";
import { afterEach, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

import { mocks } from "./oauth-facade-fixture";
import OAuthLayout from "@/app/oauth/layout";
import OAuthConsentPage from "@/app/oauth/consent/page";

afterEach(cleanup);

it("shows plain permissions and toggles scope names without submitting", () => {
  mocks.searchParams = new URLSearchParams({ client_id: "client", redirect_uri: "http://localhost:43210/callback" });
  mocks.consent.data = {
    oauthApplicationName: "agentsfleet CLI",
    clientRegistration: "preregistered",
    redirectDomain: null,
    scopes: ["openid", "profile", "email", "offline_access", "custom:read"].map(scope => ({
      scope, description: null, requiresConsent: true,
    })),
  };
  const { container } = render(<OAuthConsentPage />, {wrapper: OAuthLayout});
  const toggle = screen.getByRole("button", { name: "Show scopes" });
  const submitted = container.querySelector('input[name="scope"]');
  expect(toggle.getAttribute("type")).toBe("button");
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  expect(screen.getByText("Confirm your identity")).toBeTruthy();
  expect(screen.getByText("Read your basic profile, including your name")).toBeTruthy();
  expect(screen.getByText("See your email address and verification status")).toBeTruthy();
  expect(screen.getByText("Stay signed in until you disconnect")).toBeTruthy();
  expect(screen.getByText("If you didn’t start this sign-in, choose Deny.")).toBeTruthy();
  expect(screen.getByText("openid").hidden).toBe(true);
  expect(screen.getByText("custom:read").hidden).toBe(false);
  fireEvent.click(toggle);
  expect(screen.getByRole("button", { name: "Hide scopes" }).getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByText("openid").hidden).toBe(false);
  expect(screen.getAllByText("offline_access")).toHaveLength(1);
  fireEvent.click(toggle);
  expect(screen.getByText("openid").hidden).toBe(true);
  expect(submitted?.getAttribute("value")).toBe("openid profile email offline_access custom:read");
});
