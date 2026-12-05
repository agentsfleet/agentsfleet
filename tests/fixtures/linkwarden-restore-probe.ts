/** Disposable sandbox counterpart to the captured Linkwarden case. */
export const restoreProofFile = "CAUSE.md";
export const restoreProofLine = "Linkwarden restore acceptance receipt";
export const restoreProbeMessage = [
  "Run a restore receipt check inside this fleet's disposable workspace.",
  `Call file_write with path ${restoreProofFile} and content ${JSON.stringify(`${restoreProofLine}\n`)}.`,
  `Call file_read on ${restoreProofFile} and verify the recorded line.`,
  `Call shell with command ${JSON.stringify(`cat ${restoreProofFile}`)} to independently verify that it exited successfully.`,
  "Use those three tools explicitly before replying. Leave the result in this workspace.",
  "Do not open any URLs, connect to any app, access any repository, or publish anything.",
].join("\n");
