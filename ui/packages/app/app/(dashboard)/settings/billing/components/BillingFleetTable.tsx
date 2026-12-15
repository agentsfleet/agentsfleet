"use client";

import {Suspense} from "react";
import type {BillingFleetBreakdown} from "@/lib/api/billing_report";
import {DataTable, List, ListItem, type DataTableColumn} from "@agentsfleet/design-system";
import {useModelLabels} from "@/components/domain/models/ModelLabels";
import {modelLabel, NO_MODEL_LABELS, type ModelLabels} from "@/lib/model-labels";
import {formatBalance} from "@/lib/money";
import {formatCount} from "@/lib/turns/run-figures-format";

type Props = {rows: BillingFleetBreakdown[]};

/** Show the recorded identifiers immediately, then substitute model names without another loader. */
export function BillingFleetTable({rows}: Props) {
  return <Suspense fallback={<FleetRows rows={rows} labels={NO_MODEL_LABELS} />}>
    <NamedFleetRows rows={rows} />
  </Suspense>;
}

function NamedFleetRows({rows}: Props) {
  return <FleetRows rows={rows} labels={useModelLabels()} />;
}

function FleetRows({rows, labels}: Props & {labels: ModelLabels}) {
  return <DataTable columns={fleetColumns(labels)} rows={rows} rowKey={row => row.key ?? "setup"}
    caption="Spending by fleet" pagination={false} />;
}

function fleetColumns(labels: ModelLabels): DataTableColumn<BillingFleetBreakdown>[] {
  return [
  {key: "fleet", header: "Fleet", primary: true, cell: row => <div><p className="text-label font-semibold">{row.label ?? row.key ?? "Setup chats"}</p><p className="mt-sm text-eyebrow leading-label text-text-dim">{row.key ? "Fleet work" : "Fleet setup"}</p></div>},
  {key: "models", header: "Model", cell: row => row.models.length === 0 ? "No model usage" : <List variant="plain" className="space-y-sm text-label break-words [overflow-wrap:anywhere]">{row.models.map(model => <ListItem key={model}>{modelLabel(labels, model)}</ListItem>)}</List>},
  {key: "activities", header: "Activities", cell: row => formatCount(row.totals.activity_count)},
  {key: "charged", header: "Charged", numeric: true, cell: row => formatBalance(row.totals.charged_nanos)},
  ];
}
