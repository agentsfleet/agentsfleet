// Help, formatted the way this CLI has always formatted it.
//
// The library's own formatter is close but loses two things the previous
// renderer guaranteed, and both are load-bearing:
//
//   - **A hard 80-column ceiling.** Help is the highest-frequency, lowest-
//     stakes surface this product has, and it must not assume a wide terminal.
//     The library's GLOBAL FLAGS block pads descriptions into a column that
//     lands around 120 characters, which wraps into a mess in a default
//     terminal.
//   - **The configuration pointer.** The full environment-variable matrix
//     lives in the docs so the help stays terse and the list keeps one source
//     of truth. Losing the pointer strands anyone looking for it.
//
// Wrapping is applied to the finished document rather than reimplementing the
// layout: the library owns which sections exist and in what order, and this
// only reflows what it produced. A rewrite here would be a second help
// renderer to keep in step with the tree.

import { CliError, CliOutput } from "effect/cli";
import type { HelpDoc } from "effect/cli/HelpDoc";
import { visibleLength, wrapAt } from "../../output/text.ts";
import { palette, type StyleOpts } from "../../output/palette.ts";

const MAX_WIDTH = 80;
const NEWLINE = "\n";
const HELP_HEADING = /^(DESCRIPTION|USAGE|ARGUMENTS|FLAGS|GLOBAL FLAGS|SUBCOMMANDS|EXAMPLES)$/gmu;
const CONFIG_DOCS_URL = "https://docs.agentsfleet.net/cli/configuration";
/**
 * The one-line pointer under every help document.
 *
 * Exported so the acceptance suite asserts the same string the CLI prints
 * rather than a copy: the full environment-variable matrix lives in the docs,
 * and an inline copy here would be a second list to keep in step.
 */
export const helpTail = (): string => `\nEnvironment variables: ${CONFIG_DOCS_URL}`;
const SUGGESTION_MARKER = "Did you mean";
const HELP_POINTER = "\n\n  Run `agentsfleet --help` to see the available commands.";

// Help is laid out in two columns — a term (a flag, a subcommand) and its
// description, separated by padding. Reflowing such a line as plain prose
// collapses that padding and destroys the column, so the two halves are
// wrapped separately and the description's continuations line up under where
// the description began.
const ENTRY_PATTERN = /^(\s+)(\S(?:.*?\S)?)(\s{2,})(\S.*)$/;
const INDENT_PATTERN = /^\s*/;

// Past this, aligning the description would leave it a sliver of the line, so
// the entry breaks after its term instead and the description starts fresh.
const MAX_TERM_COLUMN = 34;
const HANGING_INDENT = "    ";



const wrapEntry = (
  indent: string,
  term: string,
  gap: string,
  description: string,
): ReadonlyArray<string> => {
  const termColumn = indent.length + term.length;
  // A term too long to align against takes the whole line, and its
  // description follows underneath rather than in a two-character gutter.
  if (termColumn + gap.length > MAX_TERM_COLUMN) {
    const margin = `${indent}${HANGING_INDENT}`;
    const wrapped = wrapAt(description, margin, MAX_WIDTH - margin.length);
    return [`${indent}${term}`, ...wrapped.map((line, i) => (i === 0 ? `${margin}${line}` : line))];
  }
  const margin = " ".repeat(termColumn + gap.length);
  const wrapped = wrapAt(description, margin, MAX_WIDTH - margin.length);
  const [first = "", ...rest] = wrapped;
  return [`${indent}${term}${gap}${first}`, ...rest];
};

const wrapLine = (line: string): ReadonlyArray<string> => {
  if (visibleLength(line) <= MAX_WIDTH) return [line];
  const entry = ENTRY_PATTERN.exec(line);
  if (entry) {
    const [, indent = "", term = "", gap = "", description = ""] = entry;
    return wrapEntry(indent, term, gap, description);
  }
  const indent = INDENT_PATTERN.exec(line)?.[0] ?? "";
  const margin = `${indent}  `;
  return wrapAt(line.trim(), margin, MAX_WIDTH - indent.length).map((l, i) =>
    i === 0 ? `${indent}${l}` : l,
  );
};

const wrapDocument = (doc: string): string =>
  doc.split(NEWLINE).flatMap(wrapLine).join(NEWLINE);

/**
 * A mistyped command that resembles nothing gets a way forward.
 *
 * The library suggests a near match and says nothing when there is none, which
 * leaves the worst case — someone who has no idea what the commands are —
 * with a dead end. The previous renderer always pointed at `--help`, so the
 * pointer is restored for exactly the case that lacks a suggestion; adding it
 * underneath one would be telling someone to go looking for an answer already
 * printed above.
 */
const withHelpPointer = (rendered: string): string =>
  rendered.includes(SUGGESTION_MARKER) ? rendered : `${rendered}${HELP_POINTER}`;

const isUnknownSubcommand = (error: CliError.CliError): boolean =>
  error instanceof CliError.UnknownSubcommand;

/**
 * The library's formatter, reflowed to 80 columns, carrying the configuration
 * pointer, and never leaving an unknown command without a next step.
 *
 * Everything else is the library's. A second opinion about how to word
 * `Unrecognized flag` would drift from the one the parser actually uses.
 */
export const helpFormatter = (style?: StyleOpts): CliOutput.Formatter => {
  const base = CliOutput.defaultFormatter();
  const pointerFor = (
    format: (error: CliError.CliError) => string,
  ): ((error: CliError.CliError) => string) =>
    (error) =>
      isUnknownSubcommand(error) ? withHelpPointer(format(error)) : format(error);

  return {
    ...base,
    formatHelpDoc: (doc) =>
      `${wrapDocument(base.formatHelpDoc(fleetCreateHelp(doc)))
        .replace(HELP_HEADING, (heading) => palette.bold(heading, style))}${helpTail()}`,
    formatCliError: pointerFor(base.formatCliError),
    formatError: pointerFor(base.formatError),
    // The parser renders a parse failure through the PLURAL form, so this is
    // the one that actually fires for a mistyped command; the singular pair
    // above is overridden too because a caller reaching for either should get
    // the same sentence.
    formatErrors: (errors) =>
      errors.some(isUnknownSubcommand)
        ? withHelpPointer(base.formatErrors(errors))
        : base.formatErrors(errors),
  };
};

function fleetCreateHelp(doc: HelpDoc): HelpDoc {
  if (doc.commandPath?.join(" ") !== "agentsfleet fleet create" || !doc.args) return doc;
  // The handler accepts a missing argument so it can print its own usage error.
  return {
    ...doc,
    usage: doc.usage.replace("[<message>]", "<message>"),
    args: doc.args.map(arg => arg.name === "message" ? {...arg, required: true} : arg),
  };
}
