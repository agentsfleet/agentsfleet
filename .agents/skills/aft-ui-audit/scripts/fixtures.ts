import {z} from "zod";

const Text = z.string().min(1);
const Route = Text.regex(/^[a-zA-Z0-9_-]+$/);
const Section = z.object({name: Text, cases: z.array(Route).nonempty()});
const Receipt = z.object({fleetName: Text, name: Text, prompt: Text, reply: Text.optional()});
const Attachment = z.object({file: Text.optional(), question: Text, answer: Text}).passthrough();
const Data = z.object({
  scenarios: z.array(z.object({name: Text, sections: z.array(Section).nonempty()})),
  conversations: z.array(z.object({route: Route, name: Text, expected: Text, exercise: Text})),
  primes: z.array(
    z.object({
      name: Route,
      first_message: Text,
      follow_ups: z.array(Text),
      proves: z.array(Text),
      file_cases: z.array(Attachment).optional(),
    }),
  ),
  tracks: z.array(z.object({name: Text, id: Route, goal: Text, human: Text, evidence: Text, steps: z.array(Text).optional()})),
  catalog: z.array(Receipt),
  additional: z.array(Receipt),
  configured: z.array(Receipt),
  restore: z.array(Receipt.extend({caseId: Route})),
  preferences: z.array(Receipt),
});

export type Scenario = {
  title: string;
  kind: "story" | "setup" | "track" | "receipt" | "preference";
  expected: string[];
  prompts: string[];
  files?: z.infer<typeof Attachment>[];
  instructions?: string;
  tool?: string;
  reply?: string;
  privacyHidden?: boolean;
};

/** The recorded examples the reference page carries, by route. */
export function readScenarios(html: string): Map<string, Scenario> {
  const raw = html.match(/<script type="application\/json" id="fleet-verification-fixtures">([\s\S]*?)<\/script>/)?.[1];
  if (!raw) throw new Error("Missing fleet-verification-fixtures");
  const data = Data.parse(JSON.parse(raw));
  const cases = new Map<string, Scenario>();
  function add(route: string, item: Scenario) {
    if (cases.has(route)) throw new Error(`Duplicate fixture #${route}`);
    cases.set(route, item);
  }
  function receipt(item: z.infer<typeof Receipt>, route: string, privacyHidden = false) {
    add(route, {
      title: item.fleetName,
      kind: privacyHidden ? "preference" : "receipt",
      tool: item.name,
      reply: item.reply,
      privacyHidden,
      prompts: [item.prompt],
      expected: item.reply ? [item.reply] : [],
    });
  }
  for (const item of data.conversations) {
    add(item.route, {title: item.name, kind: "story", prompts: [], expected: [item.expected], instructions: item.exercise});
  }
  for (const item of data.primes) {
    add(item.name, {
      title: item.name,
      kind: "setup",
      expected: item.proves,
      files: item.file_cases,
      prompts: [item.first_message, ...item.follow_ups],
    });
  }
  for (const item of data.tracks) {
    add("hitl-" + item.id.toLowerCase(), {
      title: item.name,
      kind: "track",
      prompts: [item.goal],
      expected: [item.evidence, item.human, ...(item.steps ?? [])],
      instructions: item.human,
    });
  }
  for (const item of [...data.catalog, ...data.additional, ...data.configured]) receipt(item, "tool-" + item.name);
  for (const item of data.restore) receipt(item, item.caseId);
  data.preferences.forEach((item, i) => receipt(item, "preference-" + (i + 1), true));
  return cases;
}
