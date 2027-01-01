// The entry model behind the fleet-stream registry: one Entry per fleet, its
// published snapshot shape, and the factory that seeds a fresh entry from
// server-rendered rows. Data and construction only — the registry owns the
// map, the EventSource lifecycle, and every mutation. Split out for the same
// reason as `fleet-stream-frames.ts`: the registry's lifecycle file stays
// under the length gate and the model stays readable on its own.

import type { TurnRow } from "@/lib/api/turns";
import {
  NO_FACTS,
  latestFigures,
  type FleetFacts,
  type RunFigures,
} from "@/lib/turns/run-summary";
import { maxServerCreatedAt, mergeBackfill } from "./fleet-stream-frames";
import type { FleetTurn } from "./fleet-stream-row";
import type { ReplyStream } from "./reply-stream";
import { CHAT_CONNECTION_STATUS, type ChatConnection, type ChatConnectionStatus } from "./chat-connection";
import { HeldTurns } from "./fleet-stream-held";

export const CONNECTION_STATUS = CHAT_CONNECTION_STATUS;
export type ConnectionStatus = ChatConnectionStatus;

export type FleetStreamSnapshot = {
  turns: FleetTurn[];
  /** Turns last published to the work panel. Ordinary reply text stays in the transcript. */
  workTurns: readonly FleetTurn[];
  connectionStatus: ConnectionStatus;
  /** The next older page after recovery seeded an empty chat. */
  recoveredCursor: string | null;
  historyRecovery: "failed" | "retrying" | null;
  // What the server render and the live tail last said about the fleet
  // itself: its lifecycle status and how many approvals wait on it. The
  // console's summary strip reads these beside `latest`; both keep their
  // identity across frames that changed nothing they show.
  fleet: FleetFacts;
  // How many times a FRAME has moved `fleet` since the entry was created. A
  // server render pushes its own facts in through `reconcileServerFacts` and
  // never moves this; the hook that asked for that render compares it against
  // the value it saw when it asked, so a frame that landed while the render
  // was in flight is not rolled back by facts the server read before it.
  factsSeq: number;
  /** Read invalidations only; task rows remain authoritative on the server. */
  durableTasksSeq: number;
  /** Every gate hint invalidates approval details, even when the count is unchanged. */
  approvalsSeq: number;
  // The newest server row's figures, recomputed whenever the rows change and
  // kept by identity when the figures did not — so a subscriber selecting
  // `latest` does not re-render per chunk of a streaming reply.
  latest: RunFigures | null;
};

export type Listener = () => void;

export type Entry = {
  workspaceId: string;
  snapshot: FleetStreamSnapshot;
  /** Suppress replays of the latest version hint without retaining a task history. */
  lastTaskHint?: {durable_task_id: string; resource_version: number};
  /** Greatest daemon-owned attempt observed for each turn. */
  replyAttempts: Map<string, string>;
  /** A committed completion closes activity before asynchronous decoding finishes. */
  completedReplies: Set<string>;
  replyStreams: Map<string, ReplyStream>;
  replyGaps: Set<string>;
  /** Revocation can leave the entry cached while a turn detail read is in flight. */
  savedReads: AbortController;
  /** Only an explicit revocation retires queued sends. They can outlive the chat view. */
  sendAccess: AbortController;
  replyRecoveries: Map<string, AbortController>;
  /** Per running turn, when this tab last heard a frame for it. */
  replyHeard: Map<string, number>;
  oldestPossibleReplyMs: number;
  /** Running turns whose saved row is known to exist: a frame named it, or a
   * server read showed it. Only for these does a 404 mean the row is gone; an
   * turn still queued has no row yet. */
  replyExists: Set<string>;
  /** Current detail reads shared by gap recovery and the silence sweep. */
  runningReads: Map<string, Promise<void>>;
  /** Settled turns a backfill brought in without a body, whose saved row has
   * been read once for it. */
  bodyReads: Set<string>;
  /** Saved trace reads. A null value remembers an already finished read. */
  traceReads: Map<string, AbortController | null>;
  listeners: Set<Listener>;
  refCount: number;
  eventSource: ChatConnection | null;
  idleTimer: ReturnType<typeof setTimeout> | null;
  // Newest server-confirmed created_at (epoch ms) — advanced only by the SSR
  // seed and successful backfill pages, never by client-clock-stamped live or
  // optimistic rows, and never by a failed backfill (so a failure cannot seal
  // the gap it left).
  serverSinceMs: number | null;
  backfillInFlight: AbortController | null;
  backfillRetry: {reconnectTimer: ReturnType<typeof setTimeout> | null};
  // A recovery asked for while a walk was in flight: one more walk runs after it.
  backfillQueued: boolean;
  // A steer's frames waiting on a send's 202 to say which tab sent it.
  held: HeldTurns;
};

export const EMPTY_SNAPSHOT: FleetStreamSnapshot = Object.freeze({
  turns: [],
  workTurns: [],
  connectionStatus: CONNECTION_STATUS.CONNECTING,
  recoveredCursor: null,
  historyRecovery: null,
  fleet: NO_FACTS,
  factsSeq: 0,
  durableTasksSeq: 0,
  approvalsSeq: 0,
  latest: null,
}) as FleetStreamSnapshot;

export function createEntry(workspaceId: string, initial: TurnRow[]): Entry {
  const turns = mergeBackfill([], initial);
  return {
    workspaceId,
    snapshot: {
      turns,
      workTurns: turns,
      connectionStatus: CONNECTION_STATUS.CONNECTING,
      recoveredCursor: null,
      historyRecovery: null,
      fleet: NO_FACTS,
      factsSeq: 0,
      durableTasksSeq: 0,
      approvalsSeq: 0,
      latest: latestFigures(turns),
    },
    replyAttempts: new Map(),
    completedReplies: new Set(),
    replyStreams: new Map(),
    replyGaps: new Set(),
    savedReads: new AbortController(),
    sendAccess: new AbortController(),
    replyRecoveries: new Map(),
    replyHeard: new Map(),
    oldestPossibleReplyMs: -Infinity,
    replyExists: new Set(),
    runningReads: new Map(),
    bodyReads: new Set(),
    traceReads: new Map(),
    listeners: new Set(),
    refCount: 0,
    eventSource: null,
    idleTimer: null,
    serverSinceMs: maxServerCreatedAt(null, initial),
    backfillInFlight: null,
    backfillRetry: {reconnectTimer: null},
    backfillQueued: false,
    held: new HeldTurns(),
  };
}
