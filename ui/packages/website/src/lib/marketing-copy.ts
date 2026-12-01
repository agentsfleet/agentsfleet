export const PRODUCT_NAME = "agentsfleet";
export const LOOP_ANCHOR_ID = "how-it-works";
export const FLEET_DEFINITION = "A fleet is an AI agent for a recurring job.";
export const FLEET_RESULT = "Choose when it runs and what it can access. See each result in the same conversation.";
export const RELEASE_WATCH_TASK =
  "When a pull request merges in [your GitHub repository], tell me what changed and include a link. Ask for read access to the repository.";

export const FIRST_MESSAGE_FLOW = [
  {
    title: "Give it a job",
    description: "Your first message creates the fleet. Tell it what you need and when to run.",
  },
  {
    title: "Review what it can access",
    description: "The fleet asks before using a connected app or repository it needs. You can approve the request or deny it.",
  },
  {
    title: "Read the result",
    description: "Come back to the same conversation to see what happened and follow the links to the source.",
  },
] as const;

export const PRICING_COPY = {
  runtime: "Fleet runtime starts at $0.",
  note: "If you bring your own model key, your provider bills model usage directly.",
} as const;
