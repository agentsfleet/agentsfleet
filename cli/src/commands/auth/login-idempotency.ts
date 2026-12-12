// Abort if an existing credential is present and the operator has not
// passed --force. --no-input + no --force aborts loudly so scripts never
// silently overwrite a credential. Interactive mode prompts Y/n.

import type { CliError } from "../../errors/index.ts";

import { Effect, Option } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { Input } from "../../services/input.ts";
import { Output } from "../../services/output.ts";
import { InterruptedError } from "../../errors/index.ts";

export const idempotencyCheck = (
  opts: { readonly force: boolean; readonly noInput: boolean },
): Effect.Effect<void, CliError, CliConfig | Credentials | Input | Output> =>
  Effect.gen(function* () {
    if (opts.force) return;
    const credentials = yield* Credentials;
    const snapshot = yield* credentials.snapshot;
    if (Option.isNone(snapshot.accessToken)) return;
    const config = yield* CliConfig;
    const warning = replacementWarning(snapshot.apiUrl, config.apiUrl);
    if (opts.noInput) {
      return yield* Effect.fail(noInputAbort(warning));
    }
    const output = yield* Output;
    yield* output.warn(warning);
    const proceed = yield* promptYesNo("Replace it?");
    if (!proceed) {
      return yield* Effect.fail(
        new InterruptedError({
          detail: "login aborted — existing credential kept",
          suggestion: "re-run with --force to overwrite without prompting",
        }),
      );
    }
  });

const noInputAbort = (detail: string): InstanceType<typeof InterruptedError> =>
  new InterruptedError({
    detail,
    suggestion: "re-run interactively (without --no-input) or pass --force",
  });

const promptYesNo = (
  question: string,
): Effect.Effect<boolean, never, Input | Output> =>
  Effect.gen(function* () {
    const input = yield* Input;
    const raw = yield* input.readLine(`${question} [Y/n] `);
    if (raw === null) return false;
    const trimmed = raw.trim().toLowerCase();
    return trimmed === "" || trimmed === "y" || trimmed === "yes";
  });

const replacementWarning = (stored: string | null, target: string): string =>
  stored && stored !== target
    ? `an existing credential for ${stored} is already saved on this machine — logging into ${target} replaces it locally and LEAVES IT LIVE on ${stored}, revocable only from that deployment's dashboard`
    : "an existing credential is already saved on this machine";
