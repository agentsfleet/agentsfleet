const STATUS = {
  Ready: "ready",
  Checking: "busy",
  "0.114": "alert",
  Rebuilding: "busy",
  Pushed: "ok",
  "Watching CI": "busy",
  "CI passed": "ok",
  Healthy: "ok",
  Timeout: "alert",
  Batching: "busy",
  Replaying: "busy",
  Testing: "busy",
} as const;

type Activity = keyof typeof STATUS;

function frame(name: string, label: string, duration: number, build: Activity, test: Activity, watch: Activity) {
  const agents = [build, test, watch].map(text => ({ text, state: STATUS[text] }));
  const working = agents.some(agent => agent.state === "busy") || name === "decision";
  const tone = name === "old" || name === "timeout" ? "fail" : working ? "working" : "pass";
  return { name, label, duration, agents, tone };
}

// Zero-duration frames only advance on a visitor action.
export const SCENES = [
  frame("goal", "Preparing 0.115", 1200, "Ready", "Ready", "Ready"),
  frame("check", "Checking the build", 1150, "Checking", "Ready", "Ready"),
  frame("old", "Expected 0.115", 1450, "0.114", "Ready", "Ready"),
  frame("build", "Rebuilding 0.115", 1500, "Rebuilding", "Ready", "Ready"),
  frame("ci", "Fix pushed to GitHub", 1650, "Pushed", "Watching CI", "Ready"),
  frame("ready", "Ready to deploy", 1350, "Pushed", "CI passed", "Ready"),
  frame("deploy", "You deploy 0.115", 1200, "Pushed", "CI passed", "Ready"),
  frame("watch", "Checking production", 1700, "Pushed", "CI passed", "Checking"),
  frame("healthy", "Exports healthy", 1950, "Pushed", "CI passed", "Healthy"),
  frame("later", "5 min later", 1150, "Pushed", "CI passed", "Checking"),
  frame("timeout", "Export timed out", 1900, "Ready", "Ready", "Timeout"),
  frame("patch", "Preparing a patch", 2250, "Batching", "Replaying", "Timeout"),
  frame("retry", "Patch pushed", 1450, "Pushed", "Testing", "Timeout"),
  frame("passed", "Export test passed", 1200, "Pushed", "CI passed", "Timeout"),
  frame("decision", "Ready for your approval", 0, "Pushed", "CI passed", "Timeout"),
  frame("verify", "Checking production", 2050, "Pushed", "CI passed", "Checking"),
  frame("verified", "Exports recovered", 1600, "Pushed", "CI passed", "Healthy"),
  frame("done", "Next check in 5 min", 0, "Pushed", "CI passed", "Healthy"),
  frame("again", "Checking exports", 1650, "Pushed", "CI passed", "Checking"),
];

export const LATER = SCENES.findIndex(scene => scene.name === "later");
export const DECISION = SCENES.findIndex(scene => scene.name === "decision");
export const DONE = SCENES.findIndex(scene => scene.name === "done");
