import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import { Toast, type ToastSeverity } from "./Toast";

afterEach(() => cleanup());

describe("Toast", () => {
  it("renders the children when visible is true", () => {
    render(
      <Toast visible data-testid="t">
        Copied — paste into your terminal
      </Toast>,
    );
    expect(screen.getByTestId("t").textContent).toBe(
      "Copied — paste into your terminal",
    );
  });

  it("renders an empty output element when visible is false (layout slot preserved)", () => {
    render(
      <Toast visible={false} data-testid="t">
        invisible
      </Toast>,
    );
    const el = screen.getByTestId("t");
    expect(el.tagName).toBe("OUTPUT");
    expect((el.textContent ?? "").trim()).toBe("");
  });

  it.each<{
    label: string;
    severity?: ToastSeverity;
    expectedLive: "polite" | "assertive";
    expectedToken: string;
  }>([
    { label: "info (default)", severity: undefined, expectedLive: "polite", expectedToken: "text-text-muted" },
    { label: "success", severity: "success", expectedLive: "polite", expectedToken: "text-success" },
    { label: "warning", severity: "warning", expectedLive: "assertive", expectedToken: "text-warning" },
    { label: "destructive", severity: "destructive", expectedLive: "assertive", expectedToken: "text-destructive" },
  ])(
    "emits aria-live=$expectedLive, aria-atomic, and $expectedToken for $label severity",
    ({ severity, expectedLive, expectedToken }) => {
      render(
        <Toast visible severity={severity} data-testid="t">
          status
        </Toast>,
      );
      const el = screen.getByTestId("t");
      expect(el.getAttribute("aria-live")).toBe(expectedLive);
      expect(el.getAttribute("aria-atomic")).toBe("true");
      expect(el.className).toContain(expectedToken);
    },
  );

  it("preserves caller-supplied className alongside variant classes", () => {
    render(
      <Toast visible className="custom-marker" data-testid="t">
        ok
      </Toast>,
    );
    const cls = screen.getByTestId("t").className;
    expect(cls).toContain("custom-marker");
    expect(cls).toContain("text-text-muted");
  });

  it("drives inline transitionDuration from fadeMs (default 240 ms)", () => {
    render(
      <Toast visible data-testid="t">
        default
      </Toast>,
    );
    expect(screen.getByTestId("t").style.transitionDuration).toBe("240ms");
  });

  it("honors a custom fadeMs by writing it into inline transitionDuration", () => {
    render(
      <Toast visible fadeMs={80} data-testid="t">
        fast
      </Toast>,
    );
    expect(screen.getByTestId("t").style.transitionDuration).toBe("80ms");
  });

  it("toggles opacity classes and flips aria-hidden immediately when visible flips false", () => {
    vi.useFakeTimers();
    try {
      const { rerender } = render(
        <Toast visible data-testid="t">
          copied
        </Toast>,
      );
      const el = screen.getByTestId("t");
      expect(el.className).toContain("opacity-100");
      expect(el.getAttribute("aria-hidden")).toBe("false");
      rerender(
        <Toast visible={false} data-testid="t">
          copied
        </Toast>,
      );
      // Both opacity and aria-hidden flip immediately on the same render; the
      // fade timer is still running so screen readers do not re-announce stale
      // content while the visual fades out.
      expect(el.className).toContain("opacity-0");
      expect(el.getAttribute("aria-hidden")).toBe("true");
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps children mounted during the fade window, then unmounts them", async () => {
    vi.useFakeTimers();
    const { rerender } = render(
      <Toast visible fadeMs={200} data-testid="t">
        copied — paste
      </Toast>,
    );
    expect(screen.getByTestId("t").textContent).toBe("copied — paste");
    rerender(
      <Toast visible={false} fadeMs={200} data-testid="t">
        copied — paste
      </Toast>,
    );
    // Mid-fade (100 ms in): children still mounted so the user sees
    // the text fading rather than snapping to empty.
    await act(async () => {
      vi.advanceTimersByTime(100);
    });
    expect(screen.getByTestId("t").textContent).toBe("copied — paste");
    // Past the fade window (220 ms total > 200 ms fadeMs): children unmount.
    await act(async () => {
      vi.advanceTimersByTime(120);
    });
    expect((screen.getByTestId("t").textContent ?? "").trim()).toBe("");
    vi.useRealTimers();
  });

  it("clears a pending fade timer when re-shown before the fade resolves", async () => {
    vi.useFakeTimers();
    // Mount hidden (rendered=false) so the effect schedules a fade timer.
    const { rerender } = render(
      <Toast visible={false} fadeMs={200} data-testid="t">
        body
      </Toast>,
    );
    await act(async () => {
      vi.advanceTimersByTime(50);
    });
    // Flip visible BEFORE the 200 ms timer fires: re-render flips rendered=true
    // and the effect cleanup cancels the pending fade timer.
    rerender(
      <Toast visible fadeMs={200} data-testid="t">
        body
      </Toast>,
    );
    expect(screen.getByTestId("t").textContent).toBe("body");
    // Run well past the original 200 ms window; the cleared timer must not
    // fire setRendered(false) and blank the content.
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    expect(screen.getByTestId("t").textContent).toBe("body");
    vi.useRealTimers();
  });

  it("survives unmount mid-fade without leaking a setTimeout", async () => {
    vi.useFakeTimers();
    const errSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const { rerender, unmount } = render(
      <Toast visible fadeMs={200} data-testid="t">
        x
      </Toast>,
    );
    rerender(
      <Toast visible={false} fadeMs={200} data-testid="t">
        x
      </Toast>,
    );
    unmount();
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    // No setState-on-unmounted-component warnings allowed.
    expect(errSpy).not.toHaveBeenCalled();
    errSpy.mockRestore();
    vi.useRealTimers();
  });
});
