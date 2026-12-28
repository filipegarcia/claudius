import type { DisplayMessage } from "@/lib/client/types";

export type Turn = {
  /** The user message that opens this turn, or null if the transcript starts
   *  with non-user messages (rare — e.g. resumed session prelude). */
  lead: DisplayMessage | null;
  /** All messages belonging to the turn, in order. */
  items: DisplayMessage[];
};

/**
 * Slice the message list into "turns" — each turn begins at a user message
 * and includes every following non-user message until the next user message.
 * This lets us scope `position: sticky` per-turn so only the most recent
 * user message gets pinned at the top of the scroll viewport.
 */
export function groupTurns(messages: DisplayMessage[]): Turn[] {
  const turns: Turn[] = [];
  let current: Turn | null = null;
  for (const m of messages) {
    if (m.role === "user" || !current) {
      current = { lead: m.role === "user" ? m : null, items: [m] };
      turns.push(current);
    } else {
      current.items.push(m);
    }
  }
  return turns;
}

function sameItems(a: readonly unknown[], b: readonly unknown[]): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

/**
 * {@link groupTurns} that hands back the previous call's `Turn` object for
 * every turn whose messages are the same objects. A streamed chunk replaces
 * one message, so one turn changes and `memo()` skips all the others; without
 * this, each chunk re-rendered the whole transcript (I46).
 */
export function createTurnGrouper(): (messages: DisplayMessage[]) => Turn[] {
  let prev = new Map<string, Turn>();
  return (messages) => {
    const next = new Map<string, Turn>();
    const turns = groupTurns(messages).map((t) => {
      const key = t.items[0]!.uuid;
      const old = prev.get(key);
      const turn = old && sameItems(old.items, t.items) ? old : t;
      next.set(key, turn);
      return turn;
    });
    prev = next;
    return turns;
  };
}

/** Hands back the previous map while the entries are the same. */
export function createStableMap<K, V>(): (map: Map<K, V>) => Map<K, V> {
  let prev = new Map<K, V>();
  return (map) => {
    let same = map.size === prev.size;
    if (same) {
      for (const [k, v] of map) {
        if (!prev.has(k) || prev.get(k) !== v) {
          same = false;
          break;
        }
      }
    }
    if (!same) prev = map;
    return prev;
  };
}
