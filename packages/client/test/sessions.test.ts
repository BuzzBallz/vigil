import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { ACCOUNT_DISCRIMINATORS } from "../src/generated.ts";
import {
  CALENDAR_LEN,
  dayNumber,
  decodeCalendar,
  fromNewYork,
  nightSession,
  sessionState,
  toNewYork,
} from "../src/sessions.ts";
import type { Calendar } from "../src/sessions.ts";
import { Writer } from "./helpers.ts";

const fixture = (name: string): string =>
  readFileSync(new URL(`../../../tests/fixtures/sessions/${name}`, import.meta.url), "utf8");

const source = JSON.parse(fixture("python-calendar.json")) as {
  first_day: string;
  last_day: string;
  closures: string[];
  early_closes: string[];
};
const day = (date: string): number => Date.parse(date) / 86_400_000;
const calendar: Calendar = {
  firstDay: day(source.first_day),
  lastDay: day(source.last_day),
  closures: source.closures.map(day),
  earlyCloses: source.early_closes.map(day),
};
/** Instant of a New York wall-clock time. */
const et = (month: number, date: number, hour: number, minute = 0): number =>
  fromNewYork(dayNumber(2026, month, date), hour * 3600 + minute * 60);

describe("sessionState", () => {
  // The same comparison, classes and pinned counts as tests/sessions_cross.rs runs on the program.
  it("matches the Python vectors, with the program's classified disagreements", () => {
    const counts = { postMarket: 0, night: 0, preMarket: 0 };
    const rows = fixture("python-session-vectors.csv").trim().split("\n").slice(1);
    for (const row of rows) {
      const [ts = "", python, phase, preClose] = row.split(",");
      const state = sessionState(calendar, Number(ts));
      const session = state?.session;
      const { second } = toNewYork(Number(ts));
      if (python === "OPEN" && session === "OPEN") {
        expect(state?.pre, row).toBe(preClose === "1");
      } else if (python === "OVERNIGHT" && session === "EXTENDED") {
        expect(["pre", "post"], row).toContain(phase);
      } else if (python === "OVERNIGHT" && session === "NIGHT") {
        expect(phase, row).toBe("closed");
      } else if (python === "WEEKEND" && session === "EXTENDED" && phase === "post") {
        counts.postMarket++;
      } else if (python === "WEEKEND" && session === "NIGHT" && phase === "closed") {
        expect(second < 4 * 3600 || second >= 20 * 3600, row).toBe(true);
        counts.night++;
      } else if (python === "WEEKEND" && session === "EXTENDED" && phase === "pre") {
        counts.preMarket++;
      } else {
        expect(session, row).toBe(python);
      }
    }
    expect(rows.length).toBeGreaterThan(19_000);
    expect(counts).toEqual({ postMarket: 494, night: 656, preMarket: 412 });
  });

  it("places the Friday boundary and flags the 15 minutes before it", () => {
    expect(sessionState(calendar, et(12, 4, 19, 50))).toEqual({
      session: "EXTENDED",
      nextBoundary: et(12, 4, 20),
      nextSession: "WEEKEND",
      pre: true,
    });
    expect(sessionState(calendar, et(12, 4, 19, 44))?.pre).toBe(false);
    expect(sessionState(calendar, et(12, 5, 12))?.nextBoundary).toBe(et(12, 6, 20));
  });

  it("follows both daylight-saving changes", () => {
    const utc = (iso: string): number => Date.parse(iso) / 1000;
    expect(sessionState(calendar, utc("2026-03-08T06:59:00Z"))?.nextBoundary).toBe(
      utc("2026-03-09T00:00:00Z"),
    );
    expect(sessionState(calendar, utc("2026-11-01T05:59:00Z"))?.nextBoundary).toBe(
      utc("2026-11-02T01:00:00Z"),
    );
  });

  it("answers nothing outside the coverage, never OPEN", () => {
    const empty = { firstDay: 1, lastDay: 0, closures: [], earlyCloses: [] };
    expect(sessionState(empty, et(12, 2, 12))).toBeNull();
    // The Saturday is a closed day, but its end depends on an uncovered Monday.
    expect(sessionState(empty, et(12, 5, 12))).toBeNull();
  });
});

describe("nightSession", () => {
  it("is WEEKEND from the day that precedes a closure, NIGHT otherwise", () => {
    expect(nightSession(calendar, et(12, 3, 12))).toBe("NIGHT");
    expect(nightSession(calendar, et(12, 4, 2))).toBe("NIGHT");
    expect(nightSession(calendar, et(12, 4, 19, 50))).toBe("WEEKEND");
    expect(nightSession(calendar, et(12, 5, 12))).toBe("WEEKEND");
    expect(nightSession(calendar, et(12, 6, 2))).toBe("WEEKEND");
    expect(nightSession(calendar, et(12, 6, 12))).toBe("NIGHT");
  });
});

describe("decodeCalendar", () => {
  it("keeps the counted days of each fixed-size list", () => {
    const w = new Writer().raw(ACCOUNT_DISCRIMINATORS.Calendar).pubkey(1);
    w.uint(100, 4).uint(900, 4).uint(2, 1).uint(1, 1);
    w.uint(200, 4).uint(300, 4);
    w.padTo(8 + 32 + 10 + 48 * 4);
    w.uint(400, 4);
    expect(decodeCalendar(w.padTo(CALENDAR_LEN))).toEqual({
      firstDay: 100,
      lastDay: 900,
      closures: [200, 300],
      earlyCloses: [400],
    });
  });
});
