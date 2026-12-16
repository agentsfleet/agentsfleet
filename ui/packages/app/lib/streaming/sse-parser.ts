/** Incremental WHATWG Server-Sent Events parser for `fetch()` `ReadableStream` bodies. */
export type SseParser = Readonly<{
  feed: (chunk: Uint8Array) => void;
  flush: () => void;
}>;

export function createSseParser(onEvent: (event: string, data: string) => void): SseParser {
  const decoder = new TextDecoder("utf-8");
  let buffer = "";
  let eventName = "";
  let dataLines: string[] = [];

  const dispatch = (): void => {
    if (dataLines.length === 0) {
      eventName = "";
      return;
    }
    const name = eventName || "message";
    const data = dataLines.join("\n");
    eventName = "";
    dataLines = [];
    onEvent(name, data);
  };

  const processLine = (rawLine: string): void => {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    if (line.length === 0) {
      dispatch();
      return;
    }
    if (line.startsWith(":")) return;
    const colon = line.indexOf(":");
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    if (field === "event") {
      eventName = value;
    } else if (field === "data") {
      dataLines.push(value);
    }
  };

  const drain = (text: string): void => {
    buffer += text;
    let newline = buffer.indexOf("\n");
    while (newline !== -1) {
      processLine(buffer.slice(0, newline));
      buffer = buffer.slice(newline + 1);
      newline = buffer.indexOf("\n");
    }
  };

  return {
    feed(chunk: Uint8Array): void {
      drain(decoder.decode(chunk, { stream: true }));
    },
    flush(): void {
      drain(decoder.decode());
      if (buffer.length > 0) {
        processLine(buffer);
        buffer = "";
      }
      dispatch();
    },
  };
}
