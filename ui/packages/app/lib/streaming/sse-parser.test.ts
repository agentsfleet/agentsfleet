import { describe, expect, it } from "vitest";
import { createSseParser } from "./sse-parser";

const enc = new TextEncoder();

describe("createSseParser", () => {
  it("parses chunked named events, multi-line data, comments, CRLF, and split UTF-8", () => {
    const received: Array<[string, string]> = [];
    const parser = createSseParser((event, data) => received.push([event, data]));

    // Split a 4-byte emoji (🦉 = F0 9F A6 89) across two chunks.
    const owl = enc.encode("🦉");
    parser.feed(enc.encode(": comment ignored\r\nevent: chunk\r\ndata: line 1\r\ndata: "));
    parser.feed(owl.slice(0, 2));
    parser.feed(owl.slice(2));
    parser.feed(enc.encode("\r\n\r\ndata:default message\n\nevent: heartbeat\ndata: {}\n\n"));
    parser.flush();

    expect(received).toEqual([
      ["chunk", "line 1\n🦉"],
      ["message", "default message"],
      ["heartbeat", "{}"],
    ]);
  });

  it("flushes a trailing frame without a final blank line, ignores unknown fields, and handles colonless lines", () => {
    const received: Array<[string, string]> = [];
    const parser = createSseParser((event, data) => received.push([event, data]));

    parser.feed(enc.encode("\n\nevent: only-name\n\nid: 42\nretry: 1000\ndata\n\nevent: turn_complete\ndata: final"));
    parser.flush();

    expect(received).toEqual([
      ["message", ""],
      ["turn_complete", "final"],
    ]);
  });
});
