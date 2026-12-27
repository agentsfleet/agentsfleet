import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { Button, buttonClassName, buttonVariants } from "./Button";

describe("Button", () => {
  it("defaults to type=button to avoid accidental form submits and honors explicit type", () => {
    render(
      <form>
        <Button>Cancel</Button>
        <Button type="submit">Save</Button>
      </form>,
    );
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveAttribute("type", "button");
    expect(screen.getByRole("button", { name: "Save" })).toHaveAttribute("type", "submit");
  });

  it("omits type when rendering a non-button child via asChild", () => {
    render(
      <Button asChild>
        <a href="/settings">Settings</a>
      </Button>,
    );
    const link = screen.getByRole("link", { name: "Settings" });
    expect(link).not.toHaveAttribute("type");
  });

  it("exposes buttonClassName matching buttonVariants", () => {
    expect(buttonClassName()).toBe(buttonVariants({ variant: "default", size: "default" }));
    expect(buttonClassName("ghost", "compact")).toBe(buttonVariants({ variant: "ghost", size: "compact" }));
  });
});
