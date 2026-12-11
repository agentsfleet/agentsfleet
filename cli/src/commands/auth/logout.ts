// `agentsfleet logout` — revoke this machine's durable CLI credential and clear
// local state without touching any browser session.

import { Effect, Option } from "effect";
import { Analytics } from "../../services/telemetry/analytics.service.ts";
import { getConfigDir } from "../../services/telemetry/consent.ts";
import { clearDistinctId } from "../../services/telemetry/identity.ts";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { ValidationError, type CliError } from "../../errors/index.ts";
import { EVT_LOGOUT_COMPLETED } from "../../constants/analytics-events.ts";
import { revokeCredential } from "./login-exchange.ts";

export interface LogoutFlags {
  readonly all: boolean;
}

const LOGGED_OUT = "Logged out" as const;
const STATUS_OK = "ok" as const;
const REVOKE = { ok: "ok", failed: "failed" } as const;

const renderLogoutOutcome = (
  credentialError: string | null,
): Effect.Effect<void, never, CliConfig | Output> =>
  Effect.gen(function* () {
    const output = yield* Output;
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(LOGGED_OUT, {
        status: STATUS_OK,
        logged_out: true,
        credential_revoke: credentialError ? REVOKE.failed : REVOKE.ok,
      });
      return;
    }
    if (credentialError) {
      yield* output.warn(
        `this machine's credential could not be revoked (${credentialError}) — it stays live until you revoke it from the dashboard`,
      );
    }
    yield* output.success("logout complete");
  });

const rejectAllFlag: Effect.Effect<never, ValidationError, never> = Effect.fail(
  new ValidationError({
    detail: "`--all` is not accepted",
    suggestion:
      "`agentsfleet logout` already revokes this machine's credential — drop the flag",
  }),
);

export const logoutEffect = (
  flags: LogoutFlags = { all: false },
): Effect.Effect<
  void,
  CliError,
  CliConfig | Credentials | HttpClient | Output | Analytics
> =>
  Effect.gen(function* () {
    if (flags.all) return yield* rejectAllFlag;
    const credentials = yield* Credentials;
    const analytics = yield* Analytics;
    const configDir = yield* getConfigDir;

    const stored = yield* credentials.snapshot;
    const existing = stored.accessToken;
    const credentialId = stored.credentialId;
    const credentialError =
      Option.isSome(existing) && credentialId !== null
        ? yield* revokeCredential(credentialId, existing.value)
        : null;

    yield* credentials.clearAccessToken;
    yield* clearDistinctId(configDir);
    yield* analytics.capture(EVT_LOGOUT_COMPLETED);

    yield* renderLogoutOutcome(credentialError);
  });
