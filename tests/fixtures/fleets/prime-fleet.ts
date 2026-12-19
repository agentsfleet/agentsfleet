import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { z } from "zod";

const FIXTURE_DIR = dirname(fileURLToPath(import.meta.url));

const Text = z.string().min(1);
const Access = z.strictObject({
  kind: z.enum(["secret", "integration"]), name: Text,
  scope: z.strictObject({access: z.enum(["read", "write"])}).optional(),
});
const Wake = z.discriminatedUnion("kind", [
  z.strictObject({kind: z.literal("schedule"), cron: Text}),
  z.strictObject({kind: z.literal("webhook"), source: Text, secret_name: Text}),
  z.strictObject({kind: z.literal("app_event"), source: Text, events: z.array(Text).min(1)}),
  z.strictObject({kind: z.literal("mention"), source: Text}),
]);
const FileCase = z.union([
  z.strictObject({file: Text, question: Text, answer: Text}),
  z.strictObject({generated: z.literal(true), question: Text, answer: Text}),
]);
const PrimeFleetSchema = z.strictObject({
  name: Text, journey: Text, about: Text, first_message: Text,
  follow_ups: z.array(Text), remembers: z.array(Text), asks_for: z.array(Access),
  wakes_on: z.array(Wake), steers: z.array(Text), proves: z.array(Text).min(1),
  // The one repository a fleet that works on GitHub is given, as `owner/name`.
  repository: Text.optional(),
  file_cases: z.array(FileCase).min(1).optional(),
});
export type PrimeFleet = z.infer<typeof PrimeFleetSchema>;

/** A fixture fleet, as its file says it. A file whose `name` is not its own is refused. */
export function readPrimeFleet(name: string): PrimeFleet {
  const fixture = PrimeFleetSchema.parse(JSON.parse(readFileSync(join(FIXTURE_DIR, `${name}.json`), "utf8")));
  if (fixture.name !== name) throw new Error(`${name}.json names the fleet ${fixture.name}`);
  return fixture;
}

export function readPrimeFleets(): PrimeFleet[] {
  return readdirSync(FIXTURE_DIR).filter(file => file.endsWith(".json")).sort().map(file => readPrimeFleet(file.slice(0, -".json".length)));
}
