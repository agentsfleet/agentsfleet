// Output service — single audit-bearing surface for everything a
// command writes to the user. intro/info/success/warn/error render via
// the existing ui theme (preserved for visual parity); promptText and
// promptConfirm front the readline interaction.
//
// Every success/error emit carries a `meta` record. Commands attach
// `{ command, ... }` so a downstream analytics layer can correlate the
// emit with the command that produced it. The Output service itself
// is intentionally side-effect-only — the analytics correlation is
// driven by the command code, not by this service.

import type { WritableStreamLike } from "../output/capability.ts";
import type { StyleOpts } from "../output/palette.ts";
import { Effect, Layer, Context, type Scope } from "effect";
import { CliConfig } from "./config.ts";
import { clearProgress, startProgress } from "../output/progress.ts";
import { ColorMode, detectColorMode, isTty } from "../output/capability.ts";
import { BLOCK_SEVERITY, writeErrorBlock, type ErrorBlock } from "../output/error-block.ts";
import {
  ui as defaultUi,
  printKeyValue as printKeyValueRaw,
  printSection as printSectionRaw,
  printTable as printTableRaw,
  printEntityTable as printEntityTableRaw,
  type TableColumn,
  type TableRow,
  type EntityTableSpec,
  type FieldTones,
  type FormatOpts,
} from "../output/index.ts";

type Stream = NodeJS.WritableStream & {readonly isTTY?: boolean; readonly columns?: number};

/**
 * The registers this CLI writes in.
 *
 * Named as a table rather than a boolean because the fork now lives ON this
 * service, and a service that answers "am I in json mode" with a bool has no
 * room for the third register a streaming format would need. The `--json`
 * flag still selects it; the flag is the user's vocabulary and this is the
 * renderer's.
 *
 * Mirrors `OutputFormat` in supabase/cli `shared/output/output.service.ts`,
 * minus its `stream-json` arm, which nothing here emits yet.
 */
export const OUTPUT_FORMAT = {
  text: "text",
  json: "json",
} as const;

export type OutputFormat = (typeof OUTPUT_FORMAT)[keyof typeof OUTPUT_FORMAT];

/**
 * A machine payload, as the wire already carries it.
 *
 * An array arm because some commands answer with a bare list — `connector
 * list` has always emitted one — and re-keying it into `{ items }` to fit a
 * record would silently break every script indexing position zero.
 */
export type OutputData = Record<string, unknown> | ReadonlyArray<unknown>;

export interface OutputShape {
  /**
   * Which register this invocation writes in.
   *
   * On the service, not on CliConfig, so a handler asks the thing that does
   * the writing. Forty-seven sites used to read `config.jsonMode` and then
   * call `output.printJson`, pairing a fact from one service with an action
   * on another — and nothing stopped a site reading one and forgetting the
   * other.
   */
  readonly format: OutputFormat;
  /**
   * Whether this invocation's stdout is a terminal.
   *
   * On the service for the same reason `format` is: the thing that does the
   * writing is the thing that knows where it writes. Commands that render a
   * table to a terminal and the JSON envelope to a pipe ask here rather than
   * reading `process.stdout`, which would answer for the process instead of
   * the invocation and ignore an injected stream entirely.
   */
  readonly stdoutIsTty: boolean;
  /** A local terminal session can reserve and redraw its own output rows. */
  readonly screen?: { readonly stream: WritableStreamLike; readonly style: StyleOpts };
  readonly intro: (msg: string) => Effect.Effect<void>;
  readonly info: (msg: string) => Effect.Effect<void>;
  readonly write?: (text: string) => Effect.Effect<void>;
  readonly progress: (label: string) => Effect.Effect<void, never, Scope.Scope>;
  /**
   * One result, in whichever register is active.
   *
   * `data` is the machine payload. In `json` format it IS the output and
   * `msg` is dropped; in `text` the message is printed and `data` is the
   * analytics correlate. So a command cannot answer a script with something
   * it never told a person, or the reverse — both registers are supplied at
   * one call site.
   */
  readonly success: (msg: string, data?: OutputData) => Effect.Effect<void>;
  readonly warn: (msg: string) => Effect.Effect<void>;
  // Text mode renders `msg` as the head of an error block and `fields` as
  // its labelled lines (see output/error-block.ts).
  readonly error: (
    msg: string,
    meta?: { readonly fields?: ErrorBlock["fields"] },
  ) => Effect.Effect<void>;
  readonly outro: (msg: string) => Effect.Effect<void>;
  readonly printJson: (payload: unknown) => Effect.Effect<void>;
  readonly printJsonErr: (payload: unknown) => Effect.Effect<void>;
  readonly printKeyValue: (record: Record<string, string>, tones?: FieldTones) => Effect.Effect<void>;
  readonly printSection: (title: string) => Effect.Effect<void>;
  readonly printTable: (
    columns: ReadonlyArray<TableColumn>,
    rows: ReadonlyArray<TableRow>,
  ) => Effect.Effect<void>;
  readonly printEntityTable: (
    spec: EntityTableSpec,
    rows: ReadonlyArray<TableRow>,
  ) => Effect.Effect<void>;
}

export type Output = OutputShape;
export const Output = Context.Service<Output>("agentsfleet/runtime/Output");

interface StreamPair {
  readonly stdout: Stream;
  readonly stderr: Stream;
}

/** Streams plus the register they are written in. */
interface OutputConfig extends StreamPair {
  readonly format: OutputFormat;
  readonly env?: NodeJS.ProcessEnv;
}

const writeLine = (stream: Stream, line: string): void => {
  stream.write(`${line}\n`);
};

const JSON_INDENT = 2;

export const makeStdioOutput = ({ stdout, stderr, format, env }: OutputConfig): OutputShape => {
  const streamStyle = (stream: Stream): StyleOpts => ({
    env: env ?? process.env,
    stream,
    warnStream: stderr,
    mode: format === OUTPUT_FORMAT.json ? ColorMode.NONE : detectColorMode(env, stream),
  });
  const stdoutStyle = streamStyle(stdout);
  const stderrStyle = streamStyle(stderr);
  const tableOptions = (): FormatOpts => ({
    ...stdoutStyle,
    ...(stdout.columns === undefined ? {} : {widthHint: stdout.columns}),
  });
  return {
    stdoutIsTty: isTty(stdout),
    format,
    ...(isTty(stdout) && env?.TERM !== "dumb"
      ? {screen: {stream: stdout, style: stdoutStyle}} : {}),
    intro: (msg) => Effect.sync(() => writeLine(stdout, `\n${msg}`)),
    info: (msg) => Effect.sync(() => { clearProgress(stderr); writeLine(stdout, msg); }),
    write: (text) => Effect.sync(() => { clearProgress(stderr); stdout.write(text); }),
    progress: (label) => startProgress(stderr, label, format === OUTPUT_FORMAT.text && isTty(stdout), env),
    // The one call that answers both registers. In json the payload IS the
    // answer, so the human sentence is dropped rather than wrapped — a script
    // parsing this wants the record, not a record with a message in it.
    success: (msg, data) =>
      format === OUTPUT_FORMAT.json
        ? Effect.sync(() =>
            writeLine(stdout, JSON.stringify(data ?? { message: msg }, null, JSON_INDENT)),
          )
        : Effect.sync(() => writeLine(stdout, defaultUi.ok(msg, stdoutStyle))),
    warn: (msg) => Effect.sync(() => writeLine(stderr, defaultUi.warn(msg, stderrStyle))),
    error: (msg, meta) => Effect.sync(() =>
      writeErrorBlock(stderr, { severity: BLOCK_SEVERITY.error, message: msg, fields: meta?.fields ?? {} }, stderrStyle)),
    outro: (msg) => Effect.sync(() => writeLine(stdout, `\n${msg}`)),
    printJson: (payload) =>
      Effect.sync(() => writeLine(stdout, JSON.stringify(payload, null, JSON_INDENT))),
    printJsonErr: (payload) =>
      Effect.sync(() => writeLine(stderr, JSON.stringify(payload, null, JSON_INDENT))),
    printKeyValue: (record, tones) =>
      Effect.sync(() => {
        printKeyValueRaw(
          stdout,
          record,
          tableOptions(),
          tones,
        );
      }),
    printSection: (title) =>
      Effect.sync(() => {
        printSectionRaw(stdout, title, tableOptions());
      }),
    printTable: (columns, rows) =>
      Effect.sync(() => {
        printTableRaw(stdout, columns, rows, tableOptions());
      }),
    printEntityTable: (spec, rows) =>
      Effect.sync(() => {
        printEntityTableRaw(stdout, spec, rows, tableOptions());
      }),
  };
};

/** The register `--json` selects, as the renderer names it. */
const formatFor = (jsonMode: boolean): OutputFormat =>
  jsonMode ? OUTPUT_FORMAT.json : OUTPUT_FORMAT.text;

export const outputFromStreamsLayer = (
  pair: StreamPair = {stdout: process.stdout, stderr: process.stderr},
  env: NodeJS.ProcessEnv = process.env,
): Layer.Layer<Output, never, CliConfig> =>
  Layer.effect(
    Output,
    Effect.gen(function* () {
      const config = yield* CliConfig;
      return Output.of(makeStdioOutput({ ...pair, env, format: formatFor(config.jsonMode) }));
    }),
  );
