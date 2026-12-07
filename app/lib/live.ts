/**
 * A read that is repeated while a panel stays on screen: the last value is kept while the next
 * read runs and when it fails, so a panel that has shown figures never goes back to a loading line.
 */

export interface LiveState<T> {
  /** Undefined until a first read lands. */
  readonly value: T | undefined;
  readonly refreshing: boolean;
  /** Why the last read failed. `value` is still the last good one. */
  readonly error: string | null;
  /** When `value` was read, in milliseconds. */
  readonly readAt: number | null;
}

export type LiveEvent<T> =
  | { readonly type: "start" }
  | { readonly type: "done"; readonly value: T; readonly at: number }
  | { readonly type: "failed"; readonly message: string }
  | { readonly type: "reset" };

export const liveIdle = <T>(): LiveState<T> => ({
  value: undefined,
  refreshing: false,
  error: null,
  readAt: null,
});

export function liveStep<T>(state: LiveState<T>, event: LiveEvent<T>): LiveState<T> {
  switch (event.type) {
    case "start":
      return { ...state, refreshing: true };
    case "done":
      return { value: event.value, refreshing: false, error: null, readAt: event.at };
    case "failed":
      return { ...state, refreshing: false, error: event.message };
    case "reset":
      return liveIdle();
  }
}

/**
 * What a panel draws: a skeleton only before the first value, then always the figures,
 * marked while they are read again or when the last read failed.
 */
export type LivePhase = "first-load" | "unavailable" | "refreshing" | "stale" | "ready";

export function livePhase(state: LiveState<unknown>): LivePhase {
  if (state.value === undefined) {
    return state.error === null ? "first-load" : "unavailable";
  }
  if (state.refreshing) return "refreshing";
  return state.error === null ? "ready" : "stale";
}
