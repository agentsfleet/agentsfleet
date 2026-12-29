/**
 * Tenant-bootstrap helper for the e2e harness.
 *
 * Replays Clerk's `user.created` webhook against agentsfleetd's
 * POST /v1/auth/identity-events/clerk handler so each fixture user has a
 * tenant row, default workspace, and starter credit before any spec runs.
 * The wire shape mirrors the integration test at
 * rustd/crates/daemon/afd_api/tests/integration_identity_signup_live.rs (happy
 * path + replay idempotency — replaying the same user.created returns
 * `created:false` with no new rows).
 *
 * Idempotent: safe to call on every globalSetup; replays return 200 with
 * created:false.
 */
import { newMsgId, signSvix } from "./svix";
import type { ProvisionedUser } from "./clerk-admin";
import { FIXTURE_KEY, type FixtureKey } from "./constants";

// Total over FixtureKey, so a new fixture cannot silently inherit another's
// name — the previous `key === admin ? "Admin" : "Regular"` would have
// bootstrapped the operator's tenant as "Regular Fixture".
const FIXTURE_FIRST_NAME: Record<FixtureKey, string> = {
  [FIXTURE_KEY.regular]: "Regular",
  [FIXTURE_KEY.admin]: "Admin",
  [FIXTURE_KEY.operator]: "Operator",
};

// The daemon opens an account only under a primary address the provider
// verified, as a real Clerk sign-up's is, so the replay says so too.
const CLERK_EMAIL_VERIFIED = "verified" as const;

interface ClerkEmailAddress {
  id: string;
  email_address: string;
  verification: { status: typeof CLERK_EMAIL_VERIFIED };
}

interface UserCreatedPayload {
  type: "user.created";
  data: {
    id: string;
    email_addresses: Array<ClerkEmailAddress>;
    primary_email_address_id: string;
    first_name: string;
    last_name: string;
  };
}

function buildPayload(fixture: ProvisionedUser): UserCreatedPayload {
  return {
    type: "user.created",
    data: {
      id: fixture.clerkUserId,
      email_addresses: [{ id: "idn_x", email_address: fixture.email, verification: { status: CLERK_EMAIL_VERIFIED } }],
      primary_email_address_id: "idn_x",
      first_name: FIXTURE_FIRST_NAME[fixture.key],
      last_name: "Fixture",
    },
  };
}

interface BootstrapResponse {
  created: boolean;
  workspace_id: string;
  workspace_name?: string;
}

export class TenantBootstrapError extends Error {
  constructor(readonly status: number) {
    super(`Tenant bootstrap failed (HTTP ${status})`);
  }
}

export async function bootstrapTenant(fixture: ProvisionedUser): Promise<BootstrapResponse> {
  const apiUrl = process.env.NEXT_PUBLIC_API_URL;
  const secret = process.env.CLERK_WEBHOOK_SECRET;
  if (!apiUrl || !secret) {
    throw new Error("NEXT_PUBLIC_API_URL and CLERK_WEBHOOK_SECRET must be set before bootstrap");
  }

  const body = JSON.stringify(buildPayload(fixture));
  const headers = signSvix(secret, newMsgId("msg_e2e_bootstrap"), body);

  const res = await fetch(`${apiUrl}/v1/auth/identity-events/clerk`, {
    method: "POST",
    headers: { ...headers, "Content-Type": "application/json" },
    body,
  });

  if (!res.ok) {
    await res.body?.cancel();
    throw new TenantBootstrapError(res.status);
  }
  return (await res.json()) as BootstrapResponse;
}
