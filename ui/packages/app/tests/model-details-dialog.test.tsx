import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { TooltipProvider } from "@agentsfleet/design-system";
import ModelDetailsDialog from "@/app/(dashboard)/w/[workspaceId]/settings/models/components/ModelDetailsDialog";
import type { TenantModelEntry } from "@/lib/types";

// The dialog renders real design-system primitives — Time (format="relative")
// and IconAction-free header Badge — both of which sit under Radix. A relative
// Time renders a Radix Tooltip, which needs a <TooltipProvider> ancestor
// (mounted at the dashboard layout root in production, not in tests).
function renderDialog(target: TenantModelEntry) {
  return render(
    <TooltipProvider>
      <ModelDetailsDialog target={target} onOpenChange={() => {}} />
    </TooltipProvider>,
  );
}

/** Two hours in epoch-ms — old enough that the relative label is a stable "… ago". */
const TWO_HOURS_MS = 2 * 60 * 60 * 1_000;

// Base fixture: a vault-backed custom endpoint entry. `secret_ref` is the vault
// key reference (e.g. "pioneer") — the value the old "Name" row duplicated
// against Provider. `created_at` is epoch-ms two hours in the past so the
// relative label is a stable "… ago".
function makeEntry(overrides: Partial<TenantModelEntry> = {}): TenantModelEntry {
  return {
    id: "mdl_1",
    model_id: "gpt-4o", display_name: null,
    secret_ref: "pioneer",
    provider: "openai",
    kind: "provider_key",
    base_url: "https://api.example.com/v1",
    has_key: true,
    active: true,
    created_at: new Date(Date.now() - TWO_HOURS_MS).toISOString(),
    ...overrides,
  };
}

afterEach(() => cleanup());

describe("ModelDetailsDialog", () => {
  it("does not present catalogue rates as charges for a self-hosted Ollama model", () => {
    renderDialog(makeEntry({provider: "ollama"}));
    const label = screen.getByText("Input / cached input / output ($/1M)");
    expect(label.parentElement?.textContent).toContain("Unknown");
    expect(screen.getByText("Ollama")).toBeTruthy();
  });

  it("test_added_time_relative_in_header", () => {
    renderDialog(makeEntry());

    // The header carries an "Added <relative>" — a real <time> element with a
    // canonical datetime attr and a relative visible label.
    expect(screen.getByText(/added/i)).toBeTruthy();
    const timeEl = document.querySelector("time");
    expect(timeEl).not.toBeNull();
    expect(timeEl?.getAttribute("datetime")).toBeTruthy();
    expect(timeEl?.textContent).toMatch(/ago|just now|in \d/);
  });

  it("test_time_invalid_timestamp_dash", () => {
    // A NaN created_at must degrade to "—" via Time's own guard — no thrown
    // RangeError tearing down the dialog subtree.
    expect(() => renderDialog(makeEntry({ created_at: "not-an-instant" }))).not.toThrow();
    expect(document.querySelector("time")?.textContent).toBe("—");
  });
});
