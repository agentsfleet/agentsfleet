import type { Secret } from "@/lib/api/secrets";
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SECRET_KIND } from "@/lib/api/secrets-types";
import { SecretActions } from "./secret-row-cells";

afterEach(cleanup);

it("reads the full restriction list for the selected dialog only and restores focus on Escape", async () => {
  const user = userEvent.setup();
  const restrictions = vi.fn(() => Array.from({length: 100}, (_, id) => ({id: String(id), name: `Fleet ${id}`})));
  const secret: Secret = {kind: SECRET_KIND.custom_secret, host: "example.test", name: "deploy", created_at: "2020-01-15T10:30:00Z",
    get restricted_fleets() {return restrictions();}};
  render(<SecretActions secret={secret} pending={false} protectedFromDelete={false} onEdit={vi.fn()} onDelete={vi.fn()} />);
  const manage = screen.getByRole("button", {name: "Manage deploy"});
  expect(restrictions).not.toHaveBeenCalled();
  expect(manage.getAttribute("aria-haspopup")).toBe("dialog");
  manage.focus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("dialog").textContent).toContain("Fleet 98, Fleet 99. Available to all other fleets.");
  await user.keyboard("{Escape}");
  await waitFor(() => expect(document.activeElement).toBe(manage));
  expect(screen.queryByRole("dialog")).toBeNull();
});
