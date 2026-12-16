/** Incremental WHATWG Server-Sent Events parser for `fetch()` `ReadableStream` bodies. */
export type SseParser = Readonly<{
  feed: (chunk: Uint8Array) => void;
  flush: () => void;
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
  rawLine: string,
  onEvent: (event: string, data: string) => void,
): void {
  const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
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

function drainSseBuffer(
  state: SseState,
  text: string,
  onEvent: (event: string, data: string) => void,
): void {
  state.buffer += text;
  let newline = state.buffer.indexOf("\n");
  while (newline !== -1) {
    processSseLine(state, state.buffer.slice(0, newline), onEvent);
    state.buffer = state.buffer.slice(newline + 1);
    newline = state.buffer.indexOf("\n");
  }
}

export function createSseParser(onEvent: (event: string, data: string) => void): SseParser {
  const decoder = new TextDecoder("utf-8");
  const state: SseState = { buffer: "", eventName: "", dataLines: [] };
  return {
    feed(chunk: Uint8Array): void {
      drainSseBuffer(state, decoder.decode(chunk, { stream: true }), onEvent);
    },
    flush(): void {
      drainSseBuffer(state, decoder.decode(), onEvent);
      if (state.buffer.length > 0) {
        processSseLine(state, state.buffer, onEvent);
        state.buffer = "";
      }
      dispatchSseEvent(state, onEvent);
    },
  };
}
