// `billing show` — what the handler asks the API for, and what it refuses to
// ask. Limit and cursor validation with the plain balance render.

import { describe, test, expect } from "bun:test";
import { Effect, Exit } from "effect";
import { billingShowEffectFromArgs } from "../src/commands/billing/billing.ts";
import { ServerError, ValidationError } from "../src/errors/index.ts";
import {
  BILLING_PATH,
  CHARGES_PATH_PREFIX,
  ONE_CENT_NANOS,
  makeRecorder,
  outputLayer,
  credentialsLayer,
  httpClientLayer,
  configLayer,
  runWith,
  expectFailure,
} from "./helpers-billing-effect.ts";

describe("billingShowEffectFromArgs — request shape and validation", () => {
  test("GETs balance + charges with the requested raw-page limit", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(471 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({ items: [] }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    const exit = await runWith(program);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.httpCalls.sort()).toEqual(
      [BILLING_PATH, CHARGES_PATH_PREFIX].sort(),
    );
  });

  // Requests within a page forward directly; larger limits auto-page in chunks of 100.
  test.each([
    ["5", "5"],
    ["9999", "100"],
  ])("--limit %s requests ?limit=%s from the charges endpoint", async (limit, expectedPageLimit) => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(100 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({ items: [] }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    expect(rec.httpCalls).toContain(`${CHARGES_PATH_PREFIX}?limit=${expectedPageLimit}`);
  });

  // Pin tests: each literal violates the documented integer input rule.
  test.each(["0", "lots", "5garbage", "1.5", "1e2", "0x10", 1.5, Number.NaN, Number.POSITIVE_INFINITY])("rejects invalid --limit %s before making a request", async (limit) => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer(() => Effect.succeed({}) as Effect.Effect<unknown, ServerError>, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    const failure = expectFailure(await runWith(program));
    expect(failure).toBeInstanceOf(ValidationError);
    expect(failure.message).toMatch(/--limit must be a positive integer/);
    expect(rec.httpCalls).toEqual([]);
  });

  test("rejects empty --cursor", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: "",
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer(() => Effect.succeed({}) as Effect.Effect<unknown, ServerError>, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    const failure = expectFailure(await runWith(program));
    expect(failure).toBeInstanceOf(ValidationError);
    expect(failure.message).toMatch(/--cursor must not be empty/);
  });

  test("forwards --cursor URI-encoded to charges endpoint", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: "abc/=def",
    }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(100 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({ items: [] }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    expect(rec.httpCalls.some((u) => u.includes("cursor=abc%2F%3Ddef"))).toBe(true);
  });

  test("text mode renders balance, table, and footer pointer", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer({ dashboardUrl: "https://app-dev.agentsfleet.net/" })),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(471 * ONE_CENT_NANOS),
              is_exhausted: false,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({ items: [] }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    expect(rec.stdout.join("\n")).toContain("Balance  $4.71");
    expect(rec.stdout.join("\n")).toMatch(/No billable activity recorded yet\./);
    expect(rec.stdout.join("\n")).toContain(
      "ⓘ Out of credits? See https://app-dev.agentsfleet.net/settings/billing",
    );
  });

  test("exhausted balance surfaces explicit warning on stderr", async () => {
    const rec = makeRecorder();
    const program = billingShowEffectFromArgs({
      limit: undefined,
      cursor: undefined,
    }).pipe(
      Effect.provide(configLayer({ dashboardUrl: "https://dash.selfhosted.test" })),
      Effect.provide(credentialsLayer()),
      Effect.provide(
        httpClientLayer((path) => {
          if (path === BILLING_PATH) {
            return Effect.succeed({
              balance_nanos: String(0),
              is_exhausted: true,
            }) as Effect.Effect<unknown, ServerError>;
          }
          return Effect.succeed({ items: [] }) as Effect.Effect<unknown, ServerError>;
        }, rec),
      ),
      Effect.provide(outputLayer(rec)),
    );
    await runWith(program);
    expect(
      rec.stderr.some((line) =>
        line.includes("⚠ Out of credits. See https://dash.selfhosted.test/settings/billing"),
      ),
    ).toBe(true);
  });
});
