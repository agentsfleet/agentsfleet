import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { Button, buttonClassName, buttonVariants, type ButtonVariant } from "./Button";

describe("Button", () => {
  it("renders as <button type=button> by default", () => {
    render(<Button>Click</Button>);
    const btn = screen.getByRole("button", { name: "Click" });
    expect(btn.tagName).toBe("BUTTON");
    expect(btn).toHaveAttribute("type", "button");
  });

  it.each<{
    name: string;
    variant?: ButtonVariant;
    expected: string[];
    forbidden?: string[];
  }>([
    {
      name: "default",
      variant: undefined,
      expected: ["bg-cta", "text-cta-foreground"],
      forbidden: ["linear-gradient", "rounded-full"],
    },
    { name: "destructive", variant: "destructive", expected: ["bg-destructive"] },
    { name: "outline", variant: "outline", expected: ["border-border", "bg-card"] },
    { name: "secondary", variant: "secondary", expected: ["border-border", "bg-card", "text-foreground"] },
    { name: "ghost", variant: "ghost", expected: ["bg-transparent", "text-muted-foreground"] },
    { name: "link", variant: "link", expected: ["underline-offset-4", "text-pulse"] },
    {
      name: "double-border",
      variant: "double-border",
      expected: ["border-primary", "bg-transparent", "text-primary", "font-semibold"],
      forbidden: ["shadow-"],
    },
  ])("applies the $name variant classes", ({ variant, expected, forbidden = [] }) => {
    render(<Button variant={variant}>{variant ?? "Go"}</Button>);
    const cls = screen.getByRole("button").className;
    for (const token of expected) expect(cls).toContain(token);
    for (const token of forbidden) expect(cls).not.toContain(token);
  });

  it("merges a custom className via cn", () => {
    render(<Button className="extra-class">X</Button>);
    expect(screen.getByRole("button").className).toContain("extra-class");
  });

  it("fires onClick handlers", () => {
    const handler = vi.fn();
    render(<Button onClick={handler}>Click</Button>);
    screen.getByRole("button").click();
    expect(handler).toHaveBeenCalledTimes(1);
  });

  it("respects disabled prop", () => {
    const handler = vi.fn();
    render(
      <Button onClick={handler} disabled>
        Disabled
      </Button>,
    );
    const btn = screen.getByRole("button");
    expect(btn).toBeDisabled();
    btn.click();
    expect(handler).not.toHaveBeenCalled();
  });

  it("forwards ref to the underlying <button>", () => {
    const ref = { current: null as HTMLButtonElement | null };
    render(<Button ref={ref}>X</Button>);
    expect(ref.current).toBeInstanceOf(HTMLButtonElement);
  });

  it("asChild renders the provided child (e.g. <a>) with merged button classes and no type attribute", () => {
    render(
      <Button asChild variant="ghost">
        <a href="/docs" target="_blank" rel="noopener noreferrer">
          Docs
        </a>
      </Button>,
    );
    const link = screen.getByRole("link", { name: "Docs" });
    expect(link.tagName).toBe("A");
    expect(link).toHaveAttribute("href", "/docs");
    expect(link).not.toHaveAttribute("type");
    expect(link.className).toContain("bg-transparent");
    expect(link.className).toContain("text-muted-foreground");
  });

  it("SSR renders a <button> markup string with button classes", () => {
    const html = renderToStaticMarkup(<Button>Hello</Button>);
    expect(html).toMatch(/^<button /);
    expect(html).toContain("Hello");
    expect(html).toContain("text-cta-foreground");
  });

  it("SSR renders an <a> when asChild is used with a link child", () => {
    const html = renderToStaticMarkup(
      <Button asChild variant="default">
        <a href="/x">X</a>
      </Button>,
    );
    expect(html).toMatch(/^<a /);
    expect(html).toContain('href="/x"');
    expect(html).toContain("text-cta-foreground");
    expect(html).not.toContain("type=");
  });
});

describe("buttonVariants / buttonClassName", () => {
  it("buttonClassName returns the full class string for a variant", () => {
    const cls = buttonClassName("default");
    expect(cls).toContain("text-cta-foreground");
    expect(cls).toContain("rounded-control");
    expect(cls).toContain("inline-flex");
    expect(cls).toContain("font-sans");
  });

  it("buttonClassName defaults to the default variant + default size", () => {
    expect(buttonClassName()).toBe(buttonClassName("default", "default"));
  });

  it("every variant produces a distinct class string", () => {
    const variants = ["default", "destructive", "outline", "secondary", "ghost", "link", "double-border"] as const;
    const classes = variants.map((v) => buttonVariants({ variant: v }));
    expect(new Set(classes).size).toBe(variants.length);
  });

  it("standard controls share responsive size tokens", () => {
    for (const size of ["default", "sm"] as const) {
      expect(buttonVariants({ size }).split(" ")).toEqual(expect.arrayContaining(["min-h-[var(--control-height)]", "px-xl", "py-sm"]));
    }
    expect(buttonVariants({ size: "lg" }).split(" ")).toContain("h-11");
    expect(buttonVariants({ size: "icon" }).split(" ")).toEqual(expect.arrayContaining(["size-[var(--control-height)]"]));
    expect(buttonVariants({ size: "icon-compact" }).split(" ")).toEqual(expect.arrayContaining(["h-8", "w-8"]));
  });
});
