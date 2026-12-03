/**
 * The exit clock, ported from `programs/vigil/src/sessions.rs` (docs/contracts/program-interface.md,
 * "The exit clock and the credit function"), plus the decoder of the `Calendar` account it reads.
 * Instants are unix seconds; days are day numbers (days since 1970-01-01).
 */

import type { ReadonlyUint8Array } from "@solana/kit";

import { ACCOUNT_DISCRIMINATORS } from "./generated.ts";
import { openAccount } from "./reader.ts";
import type { Session } from "./view-collateral.ts";

export const CALENDAR_LEN = 311;
const MAX_CLOSURES = 48;
const MAX_EARLY_CLOSES = 16;

export interface Calendar {
  readonly firstDay: number;
  readonly lastDay: number;
  readonly closures: readonly number[];
  readonly earlyCloses: readonly number[];
}

export function decodeCalendar(data: ReadonlyUint8Array): Calendar {
  const r = openAccount(data, "Calendar", ACCOUNT_DISCRIMINATORS.Calendar, CALENDAR_LEN);
  r.pubkey();
  const firstDay = r.u32();
  const lastDay = r.u32();
  const closureCount = r.u8();
  const earlyCount = r.u8();
  const days = (length: number): number[] => Array.from({ length }, () => r.u32());
  const closures = days(MAX_CLOSURES).slice(0, closureCount);
  const earlyCloses = days(MAX_EARLY_CLOSES).slice(0, earlyCount);
  return { firstDay, lastDay, closures, earlyCloses };
}

const DAY = 86_400;
const HOUR = 3_600;
const EXTENDED_START = 4 * HOUR;
const REGULAR_OPEN = 9 * HOUR + 30 * 60;
const EARLY_CLOSE = 13 * HOUR;
const REGULAR_CLOSE = 16 * HOUR;
const EXTENDED_END = 20 * HOUR;
const BOUNDARY_TIMES = [EXTENDED_START, REGULAR_OPEN, EARLY_CLOSE, REGULAR_CLOSE, EXTENDED_END];
const EST_OFFSET = -5 * HOUR;
const EDT_OFFSET = -4 * HOUR;
const MAX_LOOKAHEAD_DAYS = 14;
export const PRE_WINDOW_SECONDS = 15 * 60;

export const dayNumber = (year: number, month: number, day: number): number =>
  Date.UTC(year, month - 1, day) / (DAY * 1000);

/** Monday = 0 ... Sunday = 6 (day 0 was a Thursday). */
const weekday = (day: number): number => (day + 3) % 7;

function nthSunday(year: number, month: number, n: number): number {
  const first = dayNumber(year, month, 1);
  return first + ((6 - weekday(first) + 7) % 7) + 7 * (n - 1);
}

/** New York's offset from UTC: daylight time from March's second Sunday to November's first. */
function utcOffset(ts: number): number {
  const year = new Date(ts * 1000).getUTCFullYear();
  const start = nthSunday(year, 3, 2) * DAY + 7 * HOUR;
  const end = nthSunday(year, 11, 1) * DAY + 6 * HOUR;
  return start <= ts && ts < end ? EDT_OFFSET : EST_OFFSET;
}

export function toNewYork(ts: number): { readonly day: number; readonly second: number } {
  const local = ts + utcOffset(ts);
  return { day: Math.floor(local / DAY), second: local - Math.floor(local / DAY) * DAY };
}

export function fromNewYork(day: number, second: number): number {
  const wall = day * DAY + second;
  return utcOffset(wall - EDT_OFFSET) === EDT_OFFSET ? wall - EDT_OFFSET : wall - EST_OFFSET;
}

type DayKind = "trading" | "early" | "closed";

/** Null: a weekday the calendar does not cover. Never guessed. */
function dayKind(calendar: Calendar, day: number): DayKind | null {
  if (weekday(day) >= 5) return "closed";
  if (day < calendar.firstDay || day > calendar.lastDay) return null;
  if (calendar.closures.includes(day)) return "closed";
  return calendar.earlyCloses.includes(day) ? "early" : "trading";
}

function evening(calendar: Calendar, day: number): Session | null {
  const next = dayKind(calendar, day + 1);
  if (next === null) return null;
  return next === "closed" ? "WEEKEND" : "NIGHT";
}

function sessionAtLocal(calendar: Calendar, day: number, second: number): Session | null {
  const kind = dayKind(calendar, day);
  if (kind === null) return null;
  if (second >= EXTENDED_END) return evening(calendar, day);
  if (kind === "closed") return "WEEKEND";
  if (second < EXTENDED_START) return "NIGHT";
  if (second < REGULAR_OPEN) return "EXTENDED";
  if (second < (kind === "early" ? EARLY_CLOSE : REGULAR_CLOSE)) return "OPEN";
  return kind === "early" ? "WEEKEND" : "EXTENDED";
}

export interface SessionState {
  readonly session: Session;
  /** First instant at which the session changes. */
  readonly nextBoundary: number;
  readonly nextSession: Session;
  /** Within 15 minutes of the boundary: the next session's weights already apply if lower. */
  readonly pre: boolean;
}

/** Null: the calendar does not cover `ts` or its next boundary, and borrowing is frozen. */
export function sessionState(calendar: Calendar, ts: number): SessionState | null {
  const { day, second } = toNewYork(ts);
  const session = sessionAtLocal(calendar, day, second);
  if (session === null) return null;
  for (let offset = 0; offset <= MAX_LOOKAHEAD_DAYS; offset++) {
    for (const time of BOUNDARY_TIMES) {
      if (offset === 0 && time <= second) continue;
      const next = sessionAtLocal(calendar, day + offset, time);
      if (next === null) return null;
      if (next !== session) {
        const nextBoundary = fromNewYork(day + offset, time);
        return {
          session,
          nextBoundary,
          nextSession: next,
          pre: nextBoundary - ts <= PRE_WINDOW_SECONDS,
        };
      }
    }
  }
  return null;
}

/**
 * The session of the coming night, or of the one under way: NIGHT before a trading day, WEEKEND
 * before a closed one. Null: not covered.
 */
export function nightSession(calendar: Calendar, ts: number): Session | null {
  const { day, second } = toNewYork(ts);
  const night = second < EXTENDED_START ? ts : fromNewYork(day, EXTENDED_END);
  return sessionState(calendar, night)?.session ?? null;
}
