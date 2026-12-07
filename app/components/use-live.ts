"use client";

import { useCallback, useEffect, useRef, useState } from "react";

import { liveIdle, liveStep } from "../lib/live.ts";
import type { LiveState } from "../lib/live.ts";

export interface Live<T> extends LiveState<T> {
  /** Reads again now; settles once the figures on screen are the new ones (or the read failed). */
  readonly refresh: () => Promise<void>;
}

/**
 * Runs `read` for `key`, then again every `everyMs` while the page is visible. The last value stays
 * on screen while it is read again; it is dropped only when `key` changes (another wallet).
 * `key` null: nothing is read.
 */
export function useLive<T>(
  key: string | null,
  read: () => Promise<T>,
  everyMs: number | null,
): Live<T> {
  const [state, setState] = useState<LiveState<T>>(liveIdle);
  const latest = useRef(read);
  const turn = useRef(0);
  const running = useRef(0);

  useEffect(() => {
    latest.current = read;
  });

  const run = useCallback(async (): Promise<void> => {
    const mine = ++turn.current;
    running.current += 1;
    setState((current) => liveStep(current, { type: "start" }));
    try {
      const value = await latest.current();
      // A read overtaken by a later one, or by another wallet, is dropped.
      if (mine === turn.current) {
        setState((current) => liveStep(current, { type: "done", value, at: Date.now() }));
      }
    } catch (error: unknown) {
      if (mine === turn.current) {
        const message = error instanceof Error ? error.message : String(error);
        setState((current) => liveStep(current, { type: "failed", message }));
      }
    } finally {
      running.current -= 1;
    }
  }, []);

  useEffect(() => {
    turn.current += 1;
    setState(liveIdle());
    if (key === null) {
      return;
    }
    void run();
    if (everyMs === null) {
      return;
    }
    const timer = setInterval(() => {
      if (document.visibilityState === "visible" && running.current === 0) {
        void run();
      }
    }, everyMs);
    return () => {
      clearInterval(timer);
    };
  }, [key, everyMs, run]);

  const refresh = useCallback(
    (): Promise<void> => (key === null ? Promise.resolve() : run()),
    [key, run],
  );
  return { ...state, refresh };
}
