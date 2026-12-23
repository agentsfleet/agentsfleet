/** Incremental WHATWG Server-Sent Events parser for `fetch()` `ReadableStream` bodies. */
export type SseParser = Readonly<{
  feed: (chunk: Uint8Array) => void;
}>;

type SseState = { buffer: string; eventName: string; dataLines: string[] };

function dispatchSseEvent(state: SseState, onEvent: (event: string, data: string) => void): void {
  if (state.dataLines.length === 0) {
    state.eventName = "";
    return;
  }
  const name = state.eventName || "message";
  const data = state.dataLines.join("\n");
  state.eventName = "";
  state.dataLines = [];
  onEvent(name, data);
}

function processSseLine(
  state: SseState,
  line: string,
  onEvent: (event: string, data: string) => void,
): void {
  if (line.length === 0) {
    dispatchSseEvent(state, onEvent);
    return;
  }
  if (line.startsWith(":")) return;
  const colon = line.indexOf(":");
  const field = colon === -1 ? line : line.slice(0, colon);
  let value = colon === -1 ? "" : line.slice(colon + 1);
  if (value.startsWith(" ")) value = value.slice(1);
  if (field === "event") {
    state.eventName = value;
  } else if (field === "data") {
    state.dataLines.push(value);
  }
}

// A blank line commits an event. As with native EventSource, an interrupted
// final event is discarded with its connection, never treated as a completion.
export function createSseParser(onEvent: (event: string, data: string) => void): SseParser {
  const decoder = new TextDecoder("utf-8");
  const state: SseState = { buffer: "", eventName: "", dataLines: [] };
  let afterCR = false;
  return {
    feed(chunk: Uint8Array): void {
      const text = decoder.decode(chunk, { stream: true });
      if (!text) return;
      // Scan only new text. A split CRLF still counts as a single line end.
      const ends = /\r\n?|\n/g;
      let start = afterCR && text.startsWith("\n") ? 1 : 0;
      ends.lastIndex = start;
      afterCR = text.endsWith("\r");
      for (let match = ends.exec(text); match; match = ends.exec(text)) {
        processSseLine(state, state.buffer + text.slice(start, match.index), onEvent);
        state.buffer = "";
        start = ends.lastIndex;
      }
      state.buffer += text.slice(start);
    },
  };
}
