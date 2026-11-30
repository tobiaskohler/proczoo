// Which events the widget has seen. Every poll carries the full set of
// creatures on stage (always applied); events come numbered, and the server
// sends only those after the cursor. A new boot id means the server
// restarted: the cursor starts over.

export interface Cursor {
  boot: number;
  seq: number;
}

/** Arguments for the next `zoo_snapshot` poll (none before the first). */
export function pollArgs(c: Cursor | null): Record<string, number> {
  return c ? { boot: c.boot, since: c.seq } : {};
}

/** The cursor after a snapshot arrived. */
export function advance(c: Cursor | null, snap: { boot: number; seq: number }): Cursor {
  if (!c || c.boot !== snap.boot) return { boot: snap.boot, seq: snap.seq };
  return { boot: c.boot, seq: Math.max(c.seq, snap.seq) };
}
