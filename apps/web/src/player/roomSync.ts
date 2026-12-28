/**
 * How a player keeps to its Watch Together room's place: the arithmetic,
 * without the element (watchTogether.ts).
 */

/** Where the room was at `at`, by this page's own clock (`performance.now()`), and whether it moves on. */
export interface Anchor {
  positionMs: number;
  running: boolean;
  at: number;
}

export function roomPosition(anchor: Anchor, now: number): number {
  return anchor.running ? anchor.positionMs + Math.max(0, now - anchor.at) : anchor.positionMs;
}

/** Further off than this, playing faster or slower would take minutes: it seeks. */
export const SEEK_PAST_MS = 3_000;
/** Paused, nothing brings it closer: it goes to the room's picture when it is this far off. */
export const PAUSED_PAST_MS = 500;
/** Off by less than this, nobody in another room hears or sees it. */
const CLOSE_MS = 80;
/** Once it plays faster or slower, it does until it is this close. */
const EVEN_MS = 25;
/** The most it plays faster or slower: voices still sound as they are. */
const MOST = 0.05;
/** How long it takes to make up what is less than the most can. */
const OVER_MS = 4_000;

/** The speed that brings a player `driftMs` behind the room (ahead: negative) back in step, from the one it has. */
export function catchUpRate(driftMs: number, rate: number): number {
  const off = Math.abs(driftMs);
  if (off < (rate === 1 ? CLOSE_MS : EVEN_MS)) return 1;
  return 1 + Math.max(-MOST, Math.min(MOST, driftMs / OVER_MS));
}
