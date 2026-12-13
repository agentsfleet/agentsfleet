import { afterAll, setDefaultTimeout } from "bun:test";

import { revokeMintedSessions } from "./fixtures/clerk-sessions.ts";
import { BUN_TEST_TIMEOUT_MS } from "./run-lane.ts";

// This live-only preload follows test/setup.ts. Its 15s unit default otherwise
// overrides the lane's --timeout 120000 and aborts multi-step fixture setup.
setDefaultTimeout(BUN_TEST_TIMEOUT_MS);

/** What the Clerk session revokes may take. */
const CLERK_REVOKE_BUDGET_MS = 20_000;

afterAll(async () => {
  await revokeMintedSessions();
}, { timeout: CLERK_REVOKE_BUDGET_MS });
