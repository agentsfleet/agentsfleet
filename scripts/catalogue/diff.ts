export type CatalogueDiff = { added: string[]; changed: string[]; deleted: string[] };

export function diffRows<T>(
  wanted: T[], live: T[], key: (row: T) => string,
  equal: (desired: T, current: T) => boolean = Bun.deepEquals,
): CatalogueDiff {
  const current = new Map(live.map(row => [key(row), row]));
  const desired = new Map(wanted.map(row => [key(row), row]));
  if (current.size !== live.length || desired.size !== wanted.length) throw new Error("Duplicate catalogue key");
  const diff: CatalogueDiff = { added: [], changed: [], deleted: [] };
  for (const [id, row] of desired) {
    const previous = current.get(id);
    if (previous === undefined) diff.added.push(id);
    else if (!equal(row, previous)) diff.changed.push(id);
  }
  for (const id of current.keys()) if (!desired.has(id)) diff.deleted.push(id);
  return diff;
}

export function hasChanges(diff: CatalogueDiff): boolean {
  return diff.added.length + diff.changed.length + diff.deleted.length > 0;
}
