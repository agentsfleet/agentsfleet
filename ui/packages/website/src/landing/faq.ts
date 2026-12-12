export const faq = [
  {
    id: "what-is-a-fleet",
    question: "What is a fleet?",
    answer: "A fleet is one AI agent with an ongoing job. It keeps your instructions, notes and tool permissions between runs. A message, a schedule or an app event can start the next run.",
  },
  {
    id: "how-agents-work",
    question: "How do agents work together?",
    answer: "A fleet can delegate work to other agents and collect their results. In the demo, Watch spots a timeout. Guffy asks Build for a patch and Test to retry the failed export. You decide when to deploy.",
  },
  {
    id: "visibility",
    question: "Who can see my fleet?",
    answer: "Everyone on your account can open its workspaces and read fleet conversations.",
  },
  {
    id: "billing",
    question: "Where can I see costs?",
    answer: "Open Usage in the account menu to see spending by fleet. Fleets share one balance for runtime. With your own model key, your provider bills you for model usage.",
  },
] as const;
