// Unit test for `agentsfleet fleet status` table rendering. Confirms statusEffect
// projects each fleet's events_processed and formats budget_used_nanos as USD
// via the shared billing formatter — guarding the field contract with the
// server's GET /fleets aggregates (events_processed + budget_used_nanos).

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";

import { archiveEffectFromId, statusEffect } from "../src/commands/fleet/fleet.ts";
import { FLEET, FLEET_ID } from "./helpers-fleet.ts";
import { CliConfig } from "../src/services/config.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { Credentials } from "../src/services/credentials.ts";

const WS_ID = "01900000-0000-7000-8000-0000000000ws";
const NANOS_3_USD = 3_000_000_000; // $3.00 in nanos — pin test: literal is the contract

const LIST_RESPONSE = {
  items: [
    { id: "01900000-0000-7000-8000-00000000a1fa", name: "alpha", status: "active", events_processed: "7", budget_used_nanos: String(NANOS_3_USD) },
    { id: "01900000-0000-7000-8000-00000000be7a", name: "beta", status: "archived", events_processed: "0", budget_used_nanos: "0" },
  ],
};

const configLayer = (): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.none(),
    jsonMode: false,
    deviceAuth: false,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
  });

const capturingOutput = (sink: Array<Record<string, string>>): Layer.Layer<Output> =>
  Layer.succeed(Output, {
    ...outputDouble(),
    printKeyValue: (kv: Record<string, string>) => {
      sink.push(kv);
      return Effect.void;
    },
  });

const httpClientLayer = (): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: <T = unknown>(_input: HttpRequestInput) =>
      Effect.succeed(LIST_RESPONSE as T),
  });

const workspacesLayer = (): Layer.Layer<Workspaces> =>
  Layer.succeed(Workspaces, {
    load: Effect.succeed({ current_workspace_id: WS_ID, items: [] }),
    save: () => Effect.void,
  });

const credentialsLayer = (): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, {
    getAccessToken: Effect.succeed(Option.some(Redacted.make("test-token"))),
    snapshot: Effect.succeed({ accessToken: Option.some(Redacted.make("test-token")), refreshToken: Option.none(), expiresAt: null, issuer: null, clientId: null, savedAt: null, apiUrl: null }),
    saveAccessToken: () => Effect.die("unused"),
    clearAccessToken: Effect.die("unused"),
  });

describe("agentsfleet fleet status — per-fleet turns + budget", () => {
  test("a status mutation reports the server's actual outcome", async () => {
    const messages: string[] = [];
    const http = Layer.succeed(HttpClient, { request: <T,>() => Effect.succeed({ ...FLEET, status: "archived" } as T) });
    await Effect.runPromise(archiveEffectFromId(FLEET_ID).pipe(
      Effect.provide(configLayer()), Effect.provide(credentialsLayer()), Effect.provide(workspacesLayer()),
      Effect.provide(http), Effect.provide(Layer.succeed(Output, {
        ...outputDouble(), success: message => Effect.sync(() => { messages.push(message); }),
      })),
    ));
    expect(messages).toEqual([`${FLEET_ID} archived.`]);
  });

  test("projects events_processed and formats budget_used_nanos as USD", async () => {
    const rows: Array<Record<string, string>> = [];
    const exit = await Effect.runPromiseExit(
      statusEffect.pipe(
        Effect.provide(configLayer()),
        Effect.provide(capturingOutput(rows)),
        Effect.provide(httpClientLayer()),
        Effect.provide(workspacesLayer()),
        Effect.provide(credentialsLayer()),
      ),
    );

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({
      Name: "alpha",
      Status: "active",
      Turns: "7",
      Budget: "$3.00",
    });
    expect(rows[1]).toMatchObject({
      Name: "beta",
      Status: "archived",
      Turns: "0",
      Budget: "$0.00",
    });
  });
});
