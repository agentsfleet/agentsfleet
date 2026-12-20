// Unit tests for fleet_secret.ts error branches that cannot be reached
// via the CLI parser (which enforces `<name>` as required). These tests call
// the exported Effect functions directly with test layers, covering:
//   - requireName fail path
//   - resolveDataSource with @- sentinel + empty stdin
//   - readStdinJson error catch path

import { describe, test, expect, mock } from "bun:test";
import { Exit } from "effect";

import {
  secretAddEffectFromFlags,
  secretShowEffectFromName,
  secretDeleteEffectFromName,
} from "../src/commands/secret/secret.ts";
import { ConfigError, ValidationError } from "../src/errors/index.ts";
import {
  failureOf,
  httpLayerReturning,
  newCapture,
  runWith,
} from "./helpers-memory-layers.ts";

const withStdinMock = async <T>(
  impl: () => Promise<string>,
  fn: () => Promise<T>,
): Promise<T> => {
  const originalText = Bun.stdin.text.bind(Bun.stdin);
  Bun.stdin.text = mock(impl);
  try {
    return await fn();
  } finally {
    Bun.stdin.text = originalText;
  }
};

// ---------------------------------------------------------------------------
// requireName fail path
// The CLI parser enforces <name> as required, so we call the effect directly
// with undefined/empty to exercise the validation branch.
// ---------------------------------------------------------------------------

describe("requireName validation", () => {
  test.each([
    {
      label: "secretAddEffectFromFlags fails when name is undefined",
      effect: () => secretAddEffectFromFlags({ name: undefined, data: '{"x":1}' }),
    },
    {
      label: "secretShowEffectFromName fails when name is undefined",
      effect: () => secretShowEffectFromName(undefined),
    },
    {
      label: "secretDeleteEffectFromName fails when name is undefined",
      effect: () => secretDeleteEffectFromName(undefined),
    },
    {
      label: "secretAddEffectFromFlags fails when name is empty string",
      effect: () => secretAddEffectFromFlags({ name: "", data: '{"x":1}' }),
    },
  ])("$label", async ({ effect }) => {
    const exit = await runWith(effect(), {
      http: httpLayerReturning({}),
      cap: newCapture(),
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/secret name is required/i);
    }
  });
});

// ---------------------------------------------------------------------------
// resolveDataSource with @- sentinel + empty stdin
// ---------------------------------------------------------------------------

describe("resolveDataSource @- sentinel paths", () => {
  test.each([
    { label: "empty", stdin: "" },
    { label: "whitespace only", stdin: "   \n  " },
  ])("fails with ValidationError when --data=@- and stdin is $label", async ({ stdin }) => {
    await withStdinMock(() => Promise.resolve(stdin), async () => {
      const exit = await runWith(
        secretAddEffectFromFlags({ name: "mykey", data: "@-" }),
        { http: httpLayerReturning({}), cap: newCapture() },
      );
      const err = failureOf(exit);
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/stdin was empty/i);
      }
    });
  });

  test("succeeds when --data=@- and stdin has valid JSON", async () => {
    await withStdinMock(() => Promise.resolve('{"token":"from-stdin"}'), async () => {
      const cap = newCapture();
      const paths: string[] = [];
      const exit = await runWith(
        secretAddEffectFromFlags({ name: "stdin-secret", data: "@-" }),
        { http: httpLayerReturning({}, paths), cap },
      );
      expect(Exit.isSuccess(exit)).toBe(true);
      expect(paths).toHaveLength(1);
      expect(cap.successes.some((s) => s.includes("stored"))).toBe(true);
    });
  });
});

// ---------------------------------------------------------------------------
// readStdinJson error catch path
// ---------------------------------------------------------------------------

describe("readStdinJson error catch path", () => {
  test("fails with ConfigError when Bun.stdin.text rejects", async () => {
    await withStdinMock(() => Promise.reject(new Error("stdin pipe broken")), async () => {
      const exit = await runWith(
        secretAddEffectFromFlags({ name: "mykey", data: "@-" }),
        { http: httpLayerReturning({}), cap: newCapture() },
      );
      const err = failureOf(exit);
      expect(err).toBeInstanceOf(ConfigError);
      if (err instanceof ConfigError) {
        expect(err.detail).toMatch(/failed to read stdin/i);
      }
    });
  });
});

