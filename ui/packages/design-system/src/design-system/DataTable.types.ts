import type * as React from "react";

import {
  PAGINATION_KIND,
  type PagePaginationProps,
} from "./Pagination";

/**
 * Structural bound the table engine requires of row data.
 *
 * Mirrored here rather than imported: v9 tightened its own row constraint from
 * unconstrained to `Record<string, any> | Array<any>`, and re-exporting that
 * type would put a TanStack name in the public props surface — which this
 * file's `onSortChange` contract deliberately avoids. The shape is copied
 * exactly, so a row type that satisfies this satisfies the engine.
 *
 * `any` rather than `unknown` is load-bearing and not laziness: callers pass
 * `interface` row types, and an interface has no implicit index signature, so
 * it is not assignable to `Record<string, unknown>`. Narrowing this bound would
 * reject every existing caller and force nine dashboard components to restate
 * their row types as aliases for no gain in safety — `T` is still whatever the
 * caller declared, and every column accessor stays checked against it.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- see note above
export type DataTableRowData = Record<string, any> | Array<any>;

export type DataTableColumn<T extends DataTableRowData> = {
  key: string;
  header: React.ReactNode;
  /** Render the cell for a row. Return a string for plain text. */
  cell: (row: T) => React.ReactNode;
  /** Scalar used by the built-in client sorter. Also opts the column into sorting. */
  sortValue?: (row: T) => string | number;
  /**
   * Orders two rows where the sort value's own order is not the one the column
   * means: a number inside a name, two names that read alike. Replaces the
   * client sorter's comparison; `sortValue` still opts the column in.
   */
  compare?: (a: T, b: T) => number;
  /** Optional right-align (common for numeric/spend cells). */
  numeric?: boolean;
  /** Emphasize the record's identity, independent of its column position. */
  primary?: boolean;
  /** Hide this column when the table has less than 40rem of available width. */
  hideOnMobile?: boolean;
  /** Override whether the header exposes a sorting control. */
  sortable?: boolean;
};

export type ClientDataTablePagination = {
  kind?: typeof PAGINATION_KIND.client;
  pageSize?: number;
  pageSizeOptions?: readonly number[];
};

export type DataTablePagination =
  | false
  | ClientDataTablePagination
  | PagePaginationProps;

export const DATA_TABLE_SURFACE = { panel: "panel", plain: "plain" } as const;
export const DATA_TABLE_ROLE = {
  table: "table", rowgroup: "rowgroup", row: "row", columnheader: "columnheader", cell: "cell",
} as const;
export type DataTableSurface = typeof DATA_TABLE_SURFACE[keyof typeof DATA_TABLE_SURFACE];

/** One caller-owned disclosure; content is rendered only for the selected row. */
export type DataTableDisclosure<T extends DataTableRowData> = {
  expandedRow: string;
  onExpandedRowChange: (key: string) => void;
  label: (row: T) => string;
  content: (row: T) => React.ReactNode;
};

export interface DataTableProps<T extends DataTableRowData> {
  columns: DataTableColumn<T>[];
  rows: T[];
  rowKey: (row: T) => string;
  caption?: string;
  onRowClick?: (row: T) => void;
  rowDisclosure?: DataTableDisclosure<T>;
  /** Plain keeps dividers and table semantics without a surrounding panel. */
  surface?: DataTableSurface;
  /** Rendered when rows.length === 0. Supplying your own disables the default. */
  empty?: React.ReactNode;
  className?: string;
  /** aria-busy while loading. Skeleton is the caller's job (Suspense fallback). */
  isLoading?: boolean;
  /** Bounds the table and pins its header. Defaults to true. */
  stickyHeader?: boolean;
  /** Additional classes for the scrollable rows viewport. */
  viewportClassName?: string;
  /** Key of the column currently driving externally controlled sorting. */
  sortKey?: string;
  sortDirection?: "ascending" | "descending";
  /** Enables externally controlled sorting without exposing TanStack types. */
  onSortChange?: (key: string) => void;
  /**
   * Local pagination by default; pass false, page, or cursor configuration to override.
   * Built-in sorting on a cursor feed applies to the rows loaded so far.
   */
  pagination?: DataTablePagination;
}
