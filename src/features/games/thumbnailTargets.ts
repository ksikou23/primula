export class RunningThumbnailTargets {
  private confirmed = new Set<string>();
  private known = new Map<string, number>();
  private sequence = 0;
  private incomplete = false;

  update(gameIds: Iterable<string>, incomplete: boolean) {
    this.confirmed = new Set(gameIds);
    this.incomplete = incomplete;
    if (!incomplete) this.known.clear();
    for (const id of this.confirmed) this.known.set(id, ++this.sequence);
  }

  targets(list: ReadonlySet<string>): Set<string> {
    const retained = [...this.known]
      .filter(([id]) => !this.confirmed.has(id) && !list.has(id))
      .sort((left, right) => right[1] - left[1])
      .slice(0, 5);
    const keep = new Set([...this.confirmed, ...list, ...retained.map(([id]) => id)]);
    if (this.incomplete) {
      for (const id of this.known.keys()) {
        if (!keep.has(id)) this.known.delete(id);
      }
    }
    return new Set([...this.confirmed, ...retained.map(([id]) => id)]);
  }
}

export function estimateThumbnailCount(width: number, height: number, viewportWidth: number): number | null {
  if (![width, height, viewportWidth].every(Number.isFinite) || width <= 0 || height <= 0 || viewportWidth <= 0)
    return null;
  const contentWidth = Math.min(width, 1856);
  let columns = viewportWidth >= 1024 ? 5 : viewportWidth >= 768 ? 4 : viewportWidth >= 640 ? 3 : 2;
  if (contentWidth >= 1848) columns = 8;
  else if (contentWidth >= 1616) columns = 7;
  else if (contentWidth >= 1384) columns = 6;
  const imageWidth = (contentWidth - (columns - 1) * 16) / columns;
  if (imageWidth <= 0) return null;
  return (Math.ceil(height / (imageWidth * 1.5)) + 1) * columns;
}

export function visibleThumbnailCount(rowTops: number[], viewportHeight: number): number {
  const rows = [...new Set(rowTops)];
  const visibleRows = rows.filter((top) => top < viewportHeight).length;
  const lastRow = rows[Math.min(visibleRows, rows.length - 1)];
  return lastRow === undefined ? 0 : rowTops.filter((top) => top <= lastRow).length;
}
