// The credential exchange's own proofs: what a stored value must look like
// before it is carried on a request, what the machine label may contain, and
// that a completed login saves the minted credential rather than the session
// token it was exchanged for.
//
// The load-shape check is the one that matters most. It is the mechanism
// that makes "a session token reached disk" a failure at read rather than a
// value that quietly authenticates for a minute and then stops working, so
// each refusal case below is a regression this file exists to catch.

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";
import { Credentials, credentialsLayer } from "../src/services/credentials.ts";
import { saveCredentials } from "../src/lib/state.ts";
import {
  ERR_CLI_CREDENTIAL_EXCHANGE_FAILED,
  exchangeForCredential,
  machineName,
} from "../src/commands/auth/login-exchange.ts";
import {
  CLI_CREDENTIAL_BODY_LEN,
  CLI_CREDENTIAL_PATTERN,
  CLI_CREDENTIAL_PREFIX,
  MAX_MACHINE_NAME_LEN,
} from "../src/constants/cli-credential.ts";
import { CLI_CREDENTIALS_PATH } from "../src/lib/api-paths.ts";
import { TEST_JWT, makeRecorder } from "./login-acceptance-fixtures.ts";
import { freshFixture, runLogin } from "./login-acceptance-client.ts";
import {
  HttpClient,
  type HttpRequestInput,
} from "../src/services/http-client.ts";
import {
  AuthError,
  type CliError,
  type NetworkError,
  type ServerError,
} from "../src/errors/index.ts";
import { useFreshStateDir } from "./helpers-cli-state.ts";

useFreshStateDir();

const hex = (char: string): string => char.repeat(CLI_CREDENTIAL_BODY_LEN);
const WELL_FORMED = `${CLI_CREDENTIAL_PREFIX}${hex("a")}`;

// A Clerk session token: three dot-separated base64url segments. This is the
// exact value the check exists to keep off the wire.
const SESSION_TOKEN = "eyJhbGciOiJIUzI1NiJ9.payload-part.signature-part";

const loadToken = async (): Promise<Option.Option<string>> =>
  Effect.runPromise(
    Effect.provide(
      Effect.gen(function* () {
        const credentials = yield* Credentials;
        const token = yield* credentials.getAccessToken;
        return Option.map(token, (value) => String(value));
      }),
      credentialsLayer(process.env),
    ),
  );

// Plant a value the way a regression would: straight into the file, past the
// service that would have refused it on the way in.
const plant = async (token: string): Promise<void> => {
  await saveCredentials(process.env, {
    token,
    saved_at: Date.now(),
    session_id: "sess_shape",
    api_url: null,
    credential_id: null,
  });
};

describe("test_non_prefixed_value_is_refused_on_load", () => {
  test("a session token in the credential field reads as logged out, never as a credential", async () => {
    await plant(SESSION_TOKEN);
    expect(Option.isNone(await loadToken())).toBe(true);
  });

  test("a well-formed credential loads", async () => {
    await plant(WELL_FORMED);
    expect(Option.isSome(await loadToken())).toBe(true);
  });

  test("a tenant key in the file reads as logged out — only `AGENTSFLEET_API_KEY` carries one", async () => {
    await plant(`agt_t${hex("b")}`);
    expect(Option.isNone(await loadToken())).toBe(true);
  });

  test("the prefix alone is not enough: truncated, over-long, upper-case, and non-hex bodies are all refused", async () => {
    const malformed = [
      `${CLI_CREDENTIAL_PREFIX}${"a".repeat(CLI_CREDENTIAL_BODY_LEN - 1)}`,
      `${CLI_CREDENTIAL_PREFIX}${"a".repeat(CLI_CREDENTIAL_BODY_LEN + 1)}`,
      `${CLI_CREDENTIAL_PREFIX}${"A".repeat(CLI_CREDENTIAL_BODY_LEN)}`,
      `${CLI_CREDENTIAL_PREFIX}${"g".repeat(CLI_CREDENTIAL_BODY_LEN)}`,
      CLI_CREDENTIAL_PREFIX,
      "",
    ];
    for (const value of malformed) {
      await plant(value);
      expect(Option.isNone(await loadToken())).toBe(true);
    }
  });

  test("a well-formed credential carrying trailing bytes is refused — the check is anchored, not a prefix match", async () => {
    await plant(`${WELL_FORMED}-extra`);
    expect(Option.isNone(await loadToken())).toBe(true);
  });
});

describe("machineName", () => {
  test("a hostname inside the grammar is preserved", () => {
    expect(machineName("indy-macbook.local")).toBe("indy-macbook.local");
  });

  test("bytes outside the grammar are replaced, so a refused mint is impossible from a hostname alone", () => {
    expect(machineName("my machine")).toBe("my-machine");
    expect(machineName("hôte")).toBe("h-te");
    expect(machineName("host\nname")).toBe("host-name");
  });

  test("an over-long hostname is truncated to the server's cap", () => {
    const derived = machineName("h".repeat(MAX_MACHINE_NAME_LEN * 2));
    expect(derived.length).toBe(MAX_MACHINE_NAME_LEN);
  });

  test("a hostname that sanitizes to nothing falls back to a name inside the grammar", () => {
    expect(machineName("")).toBe("unknown-machine");
  });

  test("every derived name satisfies the grammar the endpoint enforces", () => {
    const hostnames = ["", "my machine", "hôte", "a".repeat(200), "ok.host-1_2"];
    for (const hostname of hostnames) {
      expect(machineName(hostname)).toMatch(
        new RegExp(`^[a-zA-Z0-9._-]{1,${MAX_MACHINE_NAME_LEN}}$`),
      );
    }
  });
});

// The other side of the same boundary. Here the server answered 200, but what
// it sent back is not a credential — a truncated body, a field of the wrong
// type, or the session token echoed straight back. Each shape decodes to
// nothing usable and fails the exchange with a registered code, so login has
// no value to persist. The exchange performs no writes itself, which is why
// "nothing reached disk" is structural rather than asserted here.
describe("test_unusable_mint_response_fails_the_exchange", () => {
  const MINT_METHOD = "POST" as const;
  const CREDENTIAL_ID = "cred_2a9f";

  const mintReturning = (body: unknown): Layer.Layer<HttpClient> =>
    Layer.succeed(HttpClient, {
      request: <T>(
        input: HttpRequestInput,
      ): Effect.Effect<T, NetworkError | ServerError> => {
        if (
          input.method === MINT_METHOD &&
          input.path === CLI_CREDENTIALS_PATH
        ) {
          return Effect.succeed(body as T);
        }
        return Effect.die(`unexpected ${input.method ?? "GET"} ${input.path}`);
      },
    });

  const exchange = (body: unknown) =>
    Effect.runPromiseExit(
      exchangeForCredential(Redacted.make(SESSION_TOKEN)).pipe(
        Effect.provide(mintReturning(body)),
      ),
    );

  const failureValue = <T>(exit: Exit.Exit<T, CliError>): CliError | null =>
    Exit.isFailure(exit)
      ? Option.getOrNull(Cause.findErrorOption(exit.cause))
      : null;

  const UNUSABLE: readonly (readonly [string, unknown])[] = [
    ["a null body", null],
    ["a body that is not an object at all", WELL_FORMED],
    ["no id field", { credential: WELL_FORMED }],
    ["a non-string id", { id: 7, credential: WELL_FORMED }],
    ["an empty id", { id: "", credential: WELL_FORMED }],
    ["a non-string credential", { id: CREDENTIAL_ID, credential: 7 }],
    [
      "the session token echoed back in the credential field",
      { id: CREDENTIAL_ID, credential: SESSION_TOKEN },
    ],
    [
      "the right prefix over a malformed body",
      { id: CREDENTIAL_ID, credential: `${CLI_CREDENTIAL_PREFIX}nope` },
    ],
  ];

  for (const [label, body] of UNUSABLE) {
    test(`${label} fails the exchange with the registered code`, async () => {
      const failure = failureValue(await exchange(body));
      expect(failure).toBeInstanceOf(AuthError);
      expect((failure as InstanceType<typeof AuthError>).code).toBe(
        ERR_CLI_CREDENTIAL_EXCHANGE_FAILED,
      );
    });
  }

  test("a well-formed mint response returns the credential redacted, so a stray log cannot spill it", async () => {
    const exit = await exchange({ id: CREDENTIAL_ID, credential: WELL_FORMED });
    expect(Exit.isSuccess(exit)).toBe(true);
    if (!Exit.isSuccess(exit)) return;
    expect(exit.value.id).toBe(CREDENTIAL_ID);
    expect(String(exit.value.credential)).not.toContain(WELL_FORMED);
    expect(Redacted.value(exit.value.credential)).toBe(WELL_FORMED);
  });
});

describe("what login saves", () => {
  test("login persists the minted credential, never the decrypted session token", async () => {
    const rec = makeRecorder();
    const fixture = freshFixture();
    const exit = await Effect.runPromiseExit(runLogin(rec, fixture));
    expect(Exit.isSuccess(exit)).toBe(true);

    // The session token is spent once, as the mint's authorization — the
    // sixty-second window buys one durable thing.
    expect(fixture.mintCalls.count).toBe(1);
    expect(fixture.mintCalls.authorization).toBe(TEST_JWT);

    // The label is hostname-derived and inside the server's grammar. A
    // platform label ("macos-cli") would make every Mac claim one row.
    expect(fixture.mintCalls.machineName).toMatch(/^[a-zA-Z0-9._-]{1,64}$/);

    // One write, and what it wrote is a credential the load check accepts,
    // not the session token the flow was holding.
    expect(rec.saves).toBe(1);
    expect(rec.savedToken ?? "").toMatch(CLI_CREDENTIAL_PATTERN);
    expect(rec.savedToken).not.toBe(TEST_JWT);
  });

  test("exchangeForCredential honors a custom --token-name label and ignores blank ones", async () => {
    const seen: string[] = [];
    const http = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) => {
        const body = input.body as { readonly machine_name?: string };
        seen.push(body.machine_name ?? "");
        return Effect.succeed({ id: "0190f5a2-4b2d-7c11-8d5e-2a5f31d98210", credential: WELL_FORMED } as T);
      },
    });
    const custom = await Effect.runPromise(
      exchangeForCredential(Redacted.make(SESSION_TOKEN), "  dev-laptop-1  ").pipe(Effect.provide(http)),
    );
    expect(custom.machineName).toBe("dev-laptop-1");
    expect(seen[0]).toBe("dev-laptop-1");

    const blank = await Effect.runPromise(
      exchangeForCredential(Redacted.make(SESSION_TOKEN), "   ").pipe(Effect.provide(http)),
    );
    expect(blank.machineName).toBe(machineName());
  });
});
