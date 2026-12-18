/** A snapshot as the graph needs it: what it was taken after. */
export type GraphNode = { id: string; parent: string | null };

/**
 * Where one snapshot is drawn. Lanes are the vertical lines of the graph, each waiting for the
 * snapshot named in it.
 */
export type GraphRow = {
  /** The lane of the snapshot. */
  column: number;
  /** The lanes coming from the row above, by the snapshot each waits for. */
  above: (string | null)[];
  /** The lanes going to the row below. */
  below: (string | null)[];
};

/**
 * Lays out snapshots, newest first, as a graph like `git log --graph`: a snapshot continues the
 * lane of its first child, and the lanes of its other children end at it, where they branched.
 * A parent that is not in the list ends the lane.
 */
export function layoutSnapshotGraph(nodes: GraphNode[]): GraphRow[] {
  const ids = new Set(nodes.map((node) => node.id));
  let lanes: (string | null)[] = [];
  return nodes.map((node) => {
    let column = lanes.indexOf(node.id);
    if (column < 0) {
      column = lanes.indexOf(null);
      if (column < 0) column = lanes.length;
    }
    const above = [...lanes];
    const below = lanes.map((lane) => (lane === node.id ? null : lane));
    while (below.length <= column) below.push(null);
    below[column] = node.parent !== null && ids.has(node.parent) ? node.parent : null;
    while (below.length > 0 && below[below.length - 1] === null) below.pop();
    lanes = below;
    return { column, above, below };
  });
}
