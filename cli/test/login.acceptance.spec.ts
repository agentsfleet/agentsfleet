// Login acceptance: RFC 8628 device grant end-to-end, renderings, and rollback.

import { describe, test, expect } from "bun:test";
import { Cause, Effect, Exit, Option } from "effect";
import { AuthError, MeValidationError } from "../src/errors/index.ts";
import {
  IDENTITY,
  MINTED_CREDENTIAL,
  TEST_JWT,
  makeRecorder,
} from "./login-acceptance-fixtures.ts";
import { freshFixture, runLogin } from "./login-acceptance-client.ts";
import { ACCEPTANCE_APP_URL } from "./login-acceptance-server.ts";

describe("login acceptance — RFC 8628 device grant end-to-end", () => {
  test("cli-config → device_authorization → poll → mint afc_ → /v1/users/me → exit 0", async () => {
    const rec = makeRecorder();
    const fixture = freshFixture();

    const exit = await Effect.runPromiseExit(runLogin(rec, fixture));
    if (Exit.isFailure(exit)) {
      throw new Error(`expected success, got: ${Cause.pretty(exit.cause)}`);
    }
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
    expect(rec.savedToken).not.toBe(TEST_JWT);
    expect(rec.savedSessionId).toBeNull();
    expect(fixture.mintCalls.count).toBe(1);
    expect(fixture.mintCalls.authorization).toBe(TEST_JWT);
    expect(
      rec.stdout.some((line) => line.includes(`${ACCEPTANCE_APP_URL}/oauth/device?user_code=ACPT-CODE`)),
    ).toBe(true);
    expect(
      rec.stdout.some(
        (line) =>
          line.includes(IDENTITY.display_name) && line.includes(IDENTITY.tenant_name),
      ),
    ).toBe(true);
  });
});

describe("login acceptance — jsonMode rendering + rollback", () => {
  test("a 404 on the identity read rolls back the credential it just minted", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      runLogin(rec, freshFixture(), { identityNotFound: true }),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    const err = Exit.isFailure(exit)
      ? Option.getOrNull(Cause.findErrorOption(exit.cause))
      : null;
    expect(err).toBeInstanceOf(MeValidationError);
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
    expect(rec.cleared).toBe(true);
    expect(rec.stdout.some((line) => line.includes("login complete"))).toBe(false);
  });

  test("an identity carrying no name and no address still completes the login", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      runLogin(rec, freshFixture(), {
        identity: { ...IDENTITY, display_name: undefined, email: "" },
      }),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
    expect(rec.stdout.some((line) => line.includes("login complete"))).toBe(true);
    expect(rec.stdout.some((line) => line.includes("signed in as"))).toBe(false);
  });

  test("jsonMode prints the machine-readable complete payload (no human prose)", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(runLogin(rec, freshFixture(), { jsonMode: true }));
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
    expect(rec.savedToken).not.toBe(TEST_JWT);
    expect(rec.stdout.some((l) => l.includes('"status":"complete"'))).toBe(true);
    expect(rec.stdout.some((l) => l.includes('"token_saved":true'))).toBe(true);
    expect(rec.stdout.some((l) => l.includes("login complete"))).toBe(false);
  });

  test("post-login /me ping failure rolls back the persisted credential", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(runLogin(rec, freshFixture(), { identityFails: true }));
    expect(Exit.isFailure(exit)).toBe(true);
    const err = Exit.isFailure(exit)
      ? Option.getOrNull(Cause.findErrorOption(exit.cause))
      : null;
    expect(err).toBeInstanceOf(MeValidationError);
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
    expect(rec.savedToken).not.toBe(TEST_JWT);
    expect(rec.cleared).toBe(true);
  });

  test("an identity read answered unreadably rolls back the credential", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      runLogin(rec, freshFixture(), { identityUnreadable: true }),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    const err = Exit.isFailure(exit)
      ? Option.getOrNull(Cause.findErrorOption(exit.cause))
      : null;
    expect(err).toBeInstanceOf(MeValidationError);
    expect(rec.cleared).toBe(true);
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
  });

  test("authorization_pending poll retries until approved", async () => {
    const rec = makeRecorder();
    const fixture = freshFixture();
    const exit = await Effect.runPromiseExit(
      runLogin(rec, fixture, { pendingBeforeApprove: 1 }),
    );
    if (Exit.isFailure(exit)) {
      throw new Error(`expected retry success, got: ${Cause.pretty(exit.cause)}`);
    }
    expect(rec.savedToken).toBe(MINTED_CREDENTIAL);
    expect(fixture.deviceTokenPolls.count).toBe(2);
  });
});

describe("login acceptance — the credential exchange", () => {
  test("test_failed_exchange_persists_nothing — refused mint writes nothing", async () => {
    const rec = makeRecorder();
    const fixture = freshFixture();
    const exit = await Effect.runPromiseExit(
      runLogin(rec, fixture, { mintFails: true }),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    expect(fixture.mintCalls.count).toBe(1);
    expect(rec.savedToken).toBeNull();
    const err = Exit.isFailure(exit)
      ? Option.getOrNull(Cause.findErrorOption(exit.cause))
      : null;
    expect(err).toBeInstanceOf(AuthError);
    expect((err as InstanceType<typeof AuthError>).code).toBe("UZ-AUTH-006");
  });
});
