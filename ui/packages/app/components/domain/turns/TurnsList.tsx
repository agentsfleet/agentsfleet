"use client";

import { TIME_LABEL } from "@/lib/time-labels";
import { useMemo, useState } from "react";
import nextDynamic from "next/dynamic";
import {
  Badge,
  type BadgeVariant,
  Button,
  DataTable,
  type DataTableColumn,
  EmptyState,
  PAGINATION_KIND,
  Time,
} from "@agentsfleet/design-system";
import { PulseIcon, CaretRightIcon } from "@phosphor-icons/react/ssr";
import { compareNanos, formatDollars } from "@/lib/money";
import type { TurnRow, TurnsPage } from "@/lib/api/turns";
import { TURN_STATUS, senderLabelFor } from "@/lib/turns/turn-summary";
import { MODEL_CHANGED_LABEL } from "@/lib/turns/turn-payload";
import { EVENTS } from "@/lib/analytics/events";
import { agentDisplayName } from "@/lib/fleets/agent-label";
import { AgentLabel } from "../shared/identity/AgentLabel";
import {
  groupTurnRows,
  isZeroMetricOnFailure,
  MIN_ROW_GROUP,
} from "@/lib/turns/turn-row-grouping";
import { TABLE_PAGE_SIZE_OPTIONS } from "@/lib/pagination/cursor-trail";
import { useUrlCursorPages } from "@/lib/pagination/use-url-cursor-pages";
import { formatMs } from "@/lib/utils";

const TurnDetailsDialog = nextDynamic(() => import("./TurnDetailsDialog").then(module => module.TurnDetailsDialog), {ssr: false});

export type TurnsListProps = {
  /** The page the Server Component fetched for the cursor in the URL. */
  initial: TurnsPage;
  pageSize: number;
  fleetId?: string;
};

// One label names the surface everywhere: the table caption here and the
// landmark region in turns/page.tsx — never re-spelled.
export const WORKSPACE_TURNS_LABEL = "Workspace activity";
export const FLEET_TURNS_LABEL = "Fleet activity";

const TURNS_EMPTY_TITLE = "No activity yet";
const TURNS_EMPTY_DESCRIPTION = "Fleet activity appears here.";
// An unknown figure renders a dash — never a fabricated zero.
const VALUE_UNKNOWN = "—";
const NULL_METRIC_SORT_VALUE = -1;
// The summary tooltip carries more context than the 160-char preview, but a
// multi-megabyte agent response must not ride into the DOM per row.
const TOKEN_COUNT_FORMAT = new Intl.NumberFormat();
const RUNS_PREFIX = "×";
const RUNS_CLOSED_MARK = "▸";
const RUNS_OPEN_MARK = "▾";

// Map server status → Badge variant. Untracked statuses fall through to
// the default (muted) badge — readable, not opinionated.
const STATUS_VARIANT: Record<string, BadgeVariant> = {
  [TURN_STATUS.PROCESSED]: "green",
  [TURN_STATUS.FLEET_ERROR]: "destructive",
  [TURN_STATUS.GATE_BLOCKED]: "amber",
  [TURN_STATUS.RECEIVED]: "cyan",
  [TURN_STATUS.WAITING]: "amber",
  [TURN_STATUS.SLEEPING]: "default",
  [TURN_STATUS.RECORDED]: "default",
};

// The workspace turn feed in the standard table every sibling data surface
// uses (API keys, secrets, runners, billing). One row per turn; the summary
// column carries the response preview or the plain-language failure reason.
function createTurnColumns(
  onInspect: (row: TurnRow) => void,
  runs: RunsColumn,
): DataTableColumn<TurnRow>[] {
  return [
    {
      // Leading column: which fleet, by the name it carries everywhere else.
      // This printed `01a0…7b2a` — the durable id, correct and unreadable, and
      // the same class of thing as a raw user subject in the Decided column.
      key: "fleet", primary: true,
      header: "Fleet",
      sortValue: (row) => agentDisplayName(row.fleet_id),
      cell: (row) => <AgentLabel fleetId={row.fleet_id} />,
    },
    {
      key: "time",
      header: TIME_LABEL.created,
      hideOnMobile: true,
      sortValue: (row) => Date.parse(row.created_at),
      cell: (row) => <TurnTimeCell row={row} />,
    },
    {
      key: "tokens",
      header: "Tokens",
      numeric: true,
      hideOnMobile: true,
      sortValue: (row) => row.tokens ?? NULL_METRIC_SORT_VALUE,
      cell: (row) => (
        <DimmedWhenAbsent row={row} value={row.tokens}>
          {row.tokens === null
            ? VALUE_UNKNOWN
            : TOKEN_COUNT_FORMAT.format(row.tokens)}
        </DimmedWhenAbsent>
      ),
    },
    {
      key: "duration",
      header: "Duration",
      numeric: true,
      hideOnMobile: true,
      sortValue: (row) => row.wall_ms ?? NULL_METRIC_SORT_VALUE,
      cell: (row) => (
        <DimmedWhenAbsent row={row} value={row.wall_ms}>
          {row.wall_ms === null ? VALUE_UNKNOWN : formatMs(row.wall_ms)}
        </DimmedWhenAbsent>
      ),
    },
    {
      key: "cost",
      header: "Cost",
      numeric: true,
      hideOnMobile: true,
      sortValue: (row) => row.cost_nanos ?? "",
      compare: (a, b) => compareNanos(a.cost_nanos, b.cost_nanos),
      cell: (row) => (
        <DimmedWhenAbsent row={row} value={row.cost_nanos}>
          {row.cost_nanos === null
            ? VALUE_UNKNOWN
            : formatDollars(row.cost_nanos)}
        </DimmedWhenAbsent>
      ),
    },
    {
      key: "status",
      header: "Status",
      sortValue: (row) => row.status,
      cell: (row) => (
        <Badge variant={STATUS_VARIANT[row.status] ?? "default"}>
          {row.status}
        </Badge>
      ),
    },
    {
      // Inspect is the only place a failure is explained, deliberately. A
      // Failure column here printed one sentence from `failure_label` and
      // "No failure recorded" on every healthy row, while Status already
      // flagged the failure and this dialog already showed that same sentence
      // plus its recorded cause and the fix hint.
      // Right-aligned: a row action aligns right in every table, and here it
      // keeps its place after Status (docs/DESIGN_SYSTEM.md).
      key: "details",
      header: "Details",
      numeric: true,
      cell: (row) => (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="min-h-11 sm:min-h-0"
          aria-label={`Inspect turn ${row.turn_id}`}
          onClick={() => onInspect(row)}
        >
          Inspect
          <CaretRightIcon size={14} aria-hidden="true" />
        </Button>
      ),
    },
    {
      key: "actor",
      header: "Actor",
      hideOnMobile: true,
      sortValue: (row) => senderLabelFor(row.actor),
      cell: (row) => senderLabelFor(row.actor),
    },
    {
      key: "type",
      header: "Type",
      hideOnMobile: true,
      sortValue: (row) => row.event_type,
      cell: (row) => row.event_type === EVENTS.model_changed ? MODEL_CHANGED_LABEL : row.event_type,
    },
    {
      // Trailing column: how many consecutive identical deliveries this row
      // stands for. Blank for a row that stands only for itself, so the eye
      // catches the repeats rather than a column of "×1". It closes the row
      // because the figures an operator scans for — time, tokens, duration,
      // cost — belong beside the fleet, not behind a repeat count. A count, so
      // it aligns right.
      key: "runs",
      header: "Runs",
      numeric: true,
      sortValue: (row) => runs.countFor(row) ?? 0,
      cell: (row) => <RunsCell row={row} runs={runs} />,
    },
  ];
}

export function TurnsList({ initial, pageSize, fleetId }: TurnsListProps) {
  const [selected, setSelected] = useState<TurnRow | null>(null);
  const [opened, setOpened] = useState<ReadonlySet<string>>(() => new Set());

  // The page lives in the URL; the Server Component above already fetched it.
  // Nothing is fetched here, so there is no client cache to fall out of sync
  // and no error state of its own — a failed page is the server's to report.
  const feed = useUrlCursorPages(initial.next_cursor, pageSize);

  // Runs of the same failure collapse to their first row. Page-local by
  // construction: this only ever sees the rows the server returned.
  const entries = useMemo(() => groupTurnRows(initial.items), [initial.items]);
  const items = useMemo(
    () =>
      entries.flatMap((entry) =>
        entry.rows.length < MIN_ROW_GROUP || opened.has(entry.lead.turn_id)
          ? entry.rows
          : [entry.lead],
      ),
    [entries, opened],
  );
  const runs = useMemo<RunsColumn>(() => {
    const counts = new Map<string, number>();
    for (const entry of entries) {
      if (entry.rows.length >= MIN_ROW_GROUP)
        counts.set(entry.lead.turn_id, entry.rows.length);
    }
    return {
      countFor: (row) => counts.get(row.turn_id) ?? null,
      isOpen: (row) => opened.has(row.turn_id),
      toggle: (row) =>
        setOpened((prev) => {
          const next = new Set(prev);
          if (!next.delete(row.turn_id)) next.add(row.turn_id);
          return next;
        }),
    };
  }, [entries, opened]);

  const columns = useMemo(() => {
    const all = createTurnColumns(setSelected, runs);
    return fleetId ? all.filter((column) => column.key !== "fleet") : all;
  }, [fleetId, runs]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <DataTable
        className="flex min-h-0 flex-1 flex-col"
        caption={fleetId ? FLEET_TURNS_LABEL : WORKSPACE_TURNS_LABEL}
        columns={columns}
        rows={items}
        rowKey={(row) => `${row.fleet_id}:${row.turn_id}`}
        viewportClassName="min-h-0 flex-1 max-h-none"
        pagination={{
          kind: PAGINATION_KIND.page,
          page: feed.page,
          pageSize,
          hasNext: feed.hasNext,
          totalLabel: "turns",
          onPageChange: feed.goToPage,
          pageSizeOptions: TABLE_PAGE_SIZE_OPTIONS,
          onPageSizeChange: feed.changePageSize,
          isLoading: feed.isLoading,
        }}
        empty={
          <EmptyState
            icon={<PulseIcon size={28} />}
            title={TURNS_EMPTY_TITLE}
            description={TURNS_EMPTY_DESCRIPTION}
          />
        }
      />
      {selected && <TurnDetailsDialog row={selected} onOpenChange={() => setSelected(null)} />}
    </div>
  );
}

type RunsColumn = {
  /** How many rows this one stands for, or null when it stands alone. */
  countFor: (row: TurnRow) => number | null;
  isOpen: (row: TurnRow) => boolean;
  toggle: (row: TurnRow) => void;
};

// The count is a control, not a label: it opens to the rows it covers, so an
// operator never has to take "×15" on trust.
function RunsCell({ row, runs }: { row: TurnRow; runs: RunsColumn }) {
  const count = runs.countFor(row);
  if (count === null) return null;
  const open = runs.isOpen(row);
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      aria-expanded={open}
      aria-label={`${open ? "Collapse" : "Expand"} ${count} repeated failures`}
      onClick={() => runs.toggle(row)}
    >
      <Badge variant="destructive">{`${RUNS_PREFIX}${count}`}</Badge>
      <span aria-hidden="true">{open ? RUNS_OPEN_MARK : RUNS_CLOSED_MARK}</span>
    </Button>
  );
}

// A failed run's zero is an absence, not a measurement — it reports that
// nothing ran, and rendering it at full weight invites reading it as a real
// figure. A successful run's zero is a genuine result and stays.
function DimmedWhenAbsent({
  row,
  value,
  children,
}: {
  row: TurnRow;
  value: number | string | null;
  children: React.ReactNode;
}) {
  if (!isZeroMetricOnFailure(row, value)) return <>{children}</>;
  return <span className="text-muted-foreground/50">{children}</span>;
}

function TurnTimeCell({ row }: { row: TurnRow }) {
  const created = new Date(row.created_at);
  if (!isFinite(created.getTime())) return null;
  return (
    <Time
      value={created}
      format="relative"
      className="font-mono text-mono leading-mono text-muted-foreground tabular-nums"
    />
  );
}

