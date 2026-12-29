import { describe, test, expect } from "bun:test";
import {
  EXIT_CODE,
  NetworkError,
  ServerError,
  UnexpectedError,
  reasonOf,
} from "../src/errors/index.ts";

const detail = "thing broke";
const suggestion = "try again";

describe("CliError variants", () => {
  test("ServerError carries _tag, fields, and renders detail + suggestion via message getter", () => {
    const err = new ServerError({
      detail,
      suggestion,
      code: "UZ-AUTH-002",
      status: 401,
      requestId: "req-1",
    });
    expect(err._tag).toBe("ServerError");
    expect(err).toMatchObject({ code: "UZ-AUTH-002", status: 401, requestId: "req-1" });
    expect(err.message).toContain(detail);
    expect(err.message).toContain(`Suggestion: ${suggestion}`);
  });
});

describe("EXIT_CODE map", () => {
  test("NetworkError, ServerError, ValidationError, ConfigError have distinct codes", () => {
    const codes = new Set([
      EXIT_CODE.NetworkError,
      EXIT_CODE.ServerError,
      EXIT_CODE.ValidationError,
      EXIT_CODE.ConfigError,
    ]);
    expect(codes.size).toBe(4);
  });
});

describe("reasonOf — the one operator-facing failure word", () => {
  test("should surface the server's own code when it answered", () => {
    const err = new ServerError({
      detail,
      suggestion,
      code: "UZ-AUTH-002",
      status: 401,
      requestId: null,
    });
    expect(reasonOf(err)).toBe("UZ-AUTH-002");
  });
  test("should say network when the server never answered", () => {
    const err = new NetworkError({ detail, suggestion, url: "https://x" });
    expect(reasonOf(err)).toBe("network");
  });
  test("should say unexpected for every other failure class", () => {
    const err = new UnexpectedError({ detail, suggestion });
    expect(reasonOf(err)).toBe("unexpected");
  });
});
