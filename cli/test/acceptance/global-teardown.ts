import { afterAll, setDefaultTimeout } from "bun:test";

import { mintedSessions } from "./fixtures/clerk-sessions.ts";
import { CLERK_REVOKE_BUDGET_MS } from "./fixtures/constants.ts";
import { BUN_TEST_TIMEOUT_MS } from "./run-lane.ts";

// This live-only preload follows test/setup.ts. Its 15s unit default otherwise
// overrides the lane's --timeout 120000 and aborts multi-step fixture setup.
setDefaultTimeout(BUN_TEST_TIMEOUT_MS);

afterAll(async () => {
  await mintedSessions.revokeAll();
}, { timeout: CLERK_REVOKE_BUDGET_MS });
