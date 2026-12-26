// The command that prints the next page: the one the person ran, its filters
// included, from where this page ended. It is printed to be copied, so it must
// run as it stands and must not widen what the person asked for.

// Bytes a terminal acts on instead of showing. A cursor is the server's text.
const CONTROL_BYTES = /[\u0000-\u001f\u007f-\u009f]/g;
const PLAIN_WORD = /^[\w@%+=:,./-]+$/;

/** `text` as one shell word, quoted only when a shell would split or expand it. */
export const shellWord = (text: string): string => {
  const shown = text.replace(CONTROL_BYTES, "");
  return PLAIN_WORD.test(shown) ? shown : `'${shown.replaceAll("'", `'\\''`)}'`;
};

/** `command` with each flag that has a value, in the order given. */
export const nextPageCommand = (
  command: string,
  flags: Readonly<Record<string, string | undefined>>,
): string =>
  [command, ...Object.entries(flags).flatMap(([flag, value]) =>
    value === undefined || value.length === 0 ? [] : [`${flag}=${shellWord(value)}`])].join(" ");
