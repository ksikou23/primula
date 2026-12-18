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

/** Estimates how many games the list will show. The columns follow `.game-grid` in index.css. */
export function estimateThumbnailCount(width: number, height: number): number | null {
  if (![width, height].every(Number.isFinite) || width <= 0 || height <= 0) return null;
  const contentWidth = Math.min(width, 1856);
  const coverWidth = Math.max(128, Math.min((height - 340) / 3, Math.max(contentWidth / 5, 160), 240));
  const columns = Math.ceil((contentWidth + 16) / (coverWidth + 16));
  const imageWidth = (contentWidth - (columns - 1) * 16) / columns;
  return (Math.ceil(height / (imageWidth * 1.5)) + 1) * columns;
}

export function visibleThumbnailCount(rowTops: number[], viewportHeight: number): number {
  const rows = [...new Set(rowTops)];
  const visibleRows = rows.filter((top) => top < viewportHeight).length;
  const lastRow = rows[Math.min(visibleRows, rows.length - 1)];
  return lastRow === undefined ? 0 : rowTops.filter((top) => top <= lastRow).length;
}
