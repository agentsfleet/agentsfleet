import sentences from "../../../../../rustd/guffbolt/tests/fixtures/left_running.json";

/** The last line of `run_command`'s answer when it leaves a command running. The crate's own test holds the tool to it. */
export const leftRunning = (id: number) => sentences.command.replace("{id}", String(id));

/** The same line for a command started as a daemon. */
export const daemonLeftRunning = (id: number) => sentences.daemon.replace("{id}", String(id));
