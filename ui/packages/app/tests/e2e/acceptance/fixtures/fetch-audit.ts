import type { Page } from "@playwright/test";
import type { WorkspaceFetchAuditSnapshot } from "@/lib/acceptance/workspace-fetch-audit";
import { expect } from "@playwright/test";
import { z } from "zod";

const Count = z.int().nonnegative();
const Snapshot = z.object({ total: Count, byPath: z.record(z.string(), Count) });

const AUDIT_URL = "/acceptance-audit/workspace-fetches";
const NOT_FOUND_STATUS = 404;
const AUDIT_HEADERS = {
  "x-acceptance-token": process.env.AGENTSFLEET_E2E_AUDIT_TOKEN ?? "local-acceptance-audit-token",
} as const;

export async function resetAudit(page: Page): Promise<boolean> {
  const response = await page.request.post(AUDIT_URL, { headers: AUDIT_HEADERS });
  if (response.status() === NOT_FOUND_STATUS) return false;
  expect(response.ok()).toBe(true);
  return true;
}

export async function readAudit(page: Page): Promise<WorkspaceFetchAuditSnapshot> {
  const response = await page.request.get(AUDIT_URL, { headers: AUDIT_HEADERS });
  expect(response.ok()).toBe(true);
  return Snapshot.parse(await response.json());
}
