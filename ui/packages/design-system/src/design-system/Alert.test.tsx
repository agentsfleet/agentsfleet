import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { Alert, AlertTitle, AlertDescription, type AlertProps } from "./Alert";

const variants: Array<{
  variant: AlertProps["variant"];
  tokens: string[];
  expectedRole: "alert" | "status";
}> = [
  { variant: "info", tokens: ["text-info", "bg-info/10", "border-info/40"], expectedRole: "status" },
  { variant: "success", tokens: ["text-success", "bg-success/10", "border-success/40"], expectedRole: "status" },
  { variant: "warning", tokens: ["text-warning", "bg-warning/10", "border-warning/40"], expectedRole: "alert" },
  {
    variant: "destructive",
    tokens: ["text-destructive", "bg-destructive/10", "border-destructive/40"],
    expectedRole: "alert",
  },
];

describe("Alert", () => {
  it("renders each variant with the matching theme-token classes and default role", () => {
    for (const { variant, tokens, expectedRole } of variants) {
      const { container, unmount } = render(
        <Alert variant={variant}>{variant}</Alert>,
      );
      const el = container.firstChild as HTMLElement;
      for (const tok of tokens) expect(el.className).toContain(tok);
      expect(el.getAttribute("role")).toBe(expectedRole);
      unmount();
    }
  });

  it("defaults to info variant + status role when variant prop is omitted", () => {
    const { container } = render(<Alert>neutral</Alert>);
    const el = container.firstChild as HTMLElement;
    expect(el.className).toContain("text-info");
    expect(el.getAttribute("role")).toBe("status");
  });

  it("respects an explicit role override", () => {
    const { container } = render(
      <Alert variant="info" role="alert">
        loud
      </Alert>,
    );
    expect((container.firstChild as HTMLElement).getAttribute("role")).toBe("alert");
  });

  it("renders no dismiss button when onDismiss is not provided", () => {
    render(<Alert variant="info">no dismiss</Alert>);
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("forwards props to the child element when asChild is set", () => {
    const { container } = render(
      <Alert variant="info" asChild>
        <a href="/x">go</a>
      </Alert>,
    );
    const el = container.firstChild as HTMLElement;
    expect(el.tagName).toBe("A");
    expect(el.getAttribute("role")).toBe("status");
    expect(el.className).toContain("text-info");
  });

  it("merges a custom className", () => {
    const { container } = render(
      <Alert variant="info" className="custom-x">
        x
      </Alert>,
    );
    expect((container.firstChild as HTMLElement).className).toContain("custom-x");
  });

  it("fires onDismiss for each variant when a dismiss handler is supplied", () => {
    for (const { variant } of variants) {
      const onDismiss = vi.fn();
      const { unmount } = render(
        <Alert variant={variant} onDismiss={onDismiss}>
          body
        </Alert>,
      );
      fireEvent.click(screen.getByRole("button", { name: /dismiss/i }));
      expect(onDismiss).toHaveBeenCalledTimes(1);
      unmount();
    }
  });
});

describe("AlertTitle", () => {
  it("merges a caller className", () => {
    const { container } = render(
      <AlertTitle className="mb-1">Title</AlertTitle>,
    );
    const cls = (container.firstChild as HTMLElement).className;
    expect(cls).toContain("mb-1");
  });

  it("forwards arbitrary HTML attributes", () => {
    const { container } = render(
      <AlertTitle data-testid="title" id="t1">
        x
      </AlertTitle>,
    );
    const el = container.firstChild as HTMLElement;
    expect(el.getAttribute("data-testid")).toBe("title");
    expect(el.getAttribute("id")).toBe("t1");
  });
});

describe("AlertDescription", () => {
  it("merges a caller className", () => {
    const { container } = render(
      <AlertDescription className="mt-2">desc</AlertDescription>,
    );
    const cls = (container.firstChild as HTMLElement).className;
    expect(cls).toContain("mt-2");
  });

  it("composes Title + Description inside an Alert", () => {
    const { getByText } = render(
      <Alert variant="destructive">
        <div>
          <AlertTitle>Build failed</AlertTitle>
          <AlertDescription>Exit code 1.</AlertDescription>
        </div>
      </Alert>,
    );
    expect(getByText("Build failed")).toBeTruthy();
    expect(getByText("Exit code 1.")).toBeTruthy();
  });
});
