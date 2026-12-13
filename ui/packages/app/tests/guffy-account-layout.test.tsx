import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import AuthLayout from "@/app/(auth)/layout";
import SignInPage from "@/app/(auth)/sign-in/[[...sign-in]]/page";
import SignUpPage from "@/app/(auth)/sign-up/[[...sign-up]]/page";

vi.mock("@/lib/auth/client", () => ({
  AuthSignIn: () => <button>Sign in</button>,
  AuthSignUp: () => <button>Sign up</button>,
}));

afterEach(cleanup);

it.each([
  { Page: SignInPage, action: "Sign in", greeting: "Welcome back.", caption: "See what your agents did while you were away." },
  { Page: SignUpPage, action: "Sign up", greeting: "Meet Guffy.", caption: "Your fleet coordinator helps your agents work together." },
])("keeps Guffy, the greeting and $action inside the private account surface", ({ Page, action, greeting, caption }) => {
  render(<AuthLayout><Page /></AuthLayout>);

  const account = screen.getByRole("main");
  expect(account.classList.contains("ph-no-capture")).toBe(true);
  expect(account.classList.contains("ph-no-record")).toBe(true);
  expect(account.contains(screen.getByRole("button", { name: action }))).toBe(true);
  expect(account.contains(screen.getByRole("heading", { name: greeting }))).toBe(true);
  expect(account.contains(screen.getByText(caption))).toBe(true);
  const portrait = screen.getByRole("img", { name: /Guffy/ });
  expect(portrait.getAttribute("src")).toBe("/guffy.webp");
  fireEvent.click(screen.getByRole("button", {name:"Replay Guffy’s flight"}));
  expect(screen.getByRole("img", {name:/Guffy/})).not.toBe(portrait);
  expect(screen.getByRole("button", {name:action})).toBeTruthy();
});
