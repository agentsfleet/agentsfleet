import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import AuthLayout from "@/app/(auth)/layout";

it("keeps Guffy and the account form inside the private auth surface", () => {
  render(<AuthLayout><button>Continue to my fleet</button></AuthLayout>);

  const account = screen.getByRole("main");
  expect(account.classList.contains("ph-no-capture")).toBe(true);
  expect(account.classList.contains("ph-no-record")).toBe(true);
  expect(account.contains(screen.getByRole("button", { name: "Continue to my fleet" }))).toBe(true);
  expect(screen.getByRole("img", { name: /Guffy/ }).getAttribute("src")).toBe("/guffy.webp");
});
