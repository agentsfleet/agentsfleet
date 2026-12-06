import { test } from "./fixtures/chat-probe";
import { verifyFleetToolVisuals } from "./fixtures/fleet-tool-visuals";

for (const scenario of ["catalog", "linkwarden"] as const) {
  test(`actual Fleet chat renders every ${scenario} receipt at the current viewport`, async ({page, chatProbe}, info) => {
    test.setTimeout(120_000);
    await verifyFleetToolVisuals(page, chatProbe, info, scenario);
  });
}
