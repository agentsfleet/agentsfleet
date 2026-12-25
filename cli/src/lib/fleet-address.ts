// The fleet address: `@name` at the start of a text names the fleet it is for.
//
// The dashboard composer carries the same rule (ui/packages/app/lib/chat-address.ts),
// and both suites read every case in tests/fixtures/fleet-address/cases.json,
// which is what keeps the two parsers from drifting. Slack does not use it.

/** A text that opens with an address: the fleet's name, and the words for it. */
export interface FleetAddress {
  /** The saved name the address spells, lower-cased. */
  readonly name: string;
  /** The message after the address; empty when the text is the address alone. */
  readonly rest: string;
}

// After any leading whitespace: `@`, a name of ASCII letters, digits or `-`,
// then the end of the text, whitespace, `:` or `,`. That closing character and
// the whitespace after it belong to the address, not the message. How long a
// name may be is the daemon's to say: a longer one is still an address, so the
// daemon refuses it and no fleet runs the words.
const ADDRESS = /^\s*@([A-Za-z0-9-]+)(?:$|[\s:,]\s*)/u;

/** The address `text` opens with, or undefined when the text is ordinary words. */
export function readFleetAddress(text: string): FleetAddress | undefined {
  const [address, name] = ADDRESS.exec(text) ?? [];
  if (address === undefined || name === undefined) return undefined;
  return { name: name.toLowerCase(), rest: text.slice(address.length) };
}
