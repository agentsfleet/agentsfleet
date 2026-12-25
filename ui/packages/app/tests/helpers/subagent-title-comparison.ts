/** Recorded Linkwarden title comparison from the child assignment and hand-back. */
export const assignmentPreview = "Compare two strings exactly, with no tools. ACTUAL (output of the candidate transformation that removes colons from the input \"Research: notes\"): \"Research notes\". EXPECTED: \"Research: notes\". Report: (1) whether they are byte-identical (yes/no), (2) the f…";
export const fullAssignment = "Compare two strings exactly, with no tools. ACTUAL (output of the candidate transformation that removes colons from the input \"Research: notes\"): \"Research notes\". EXPECTED: \"Research: notes\". Report: (1) whether they are byte-identical (yes/no), (2) the first differing character position (1-based) and both characters there, (3) the character lengths of each string. Be terse and precise.";
export const titleReport = "1. **Byte-identical:** no.\n2. **First differing position:** 9. ACTUAL has a space (\" \"), EXPECTED has a colon (\":\").\n3. **Lengths:** ACTUAL \"Research notes\" = 14 characters. EXPECTED \"Research: notes\" = 15 characters.";

export function titleComparisonTrace(answer = titleReport) {
  return {calls: [
    {name: "spawn_agent", call_id: "1:1", arguments: {message: assignmentPreview}, status: "succeeded", duration_ms: 1, output_head: '{"agent_id":1}'},
    {name: "wait_agent", call_id: "1:3", arguments: {target: 1}, status: "succeeded", duration_ms: 1, output_head: JSON.stringify({status: "done", answer})},
  ]};
}
