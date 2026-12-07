import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { PRE_WINDOW_SECONDS, creditForRows, dayNumber, fromNewYork } from "@vigil/client";
import type { Calendar, RowName } from "@vigil/client";

import { limitSeries } from "../lib/limit-series.ts";
import type { LimitStep } from "../lib/limit-series.ts";
import { toWeights } from "../lib/weights.ts";
import { weightLines } from "../lib/weight-rows.ts";
import { riskParams } from "../lib/risk-params.ts";

const calendar: Calendar = {
  firstDay: dayNumber(2026, 12, 1),
  lastDay: dayNumber(2027, 12, 31),
  closures: [],
  earlyCloses: [],
};
const thursday = dayNumber(2026, 12, 3);
const table = riskParams.hashed.assets.find((asset) => asset.token === "AAPLx")?.weight_table;
assert.ok(table);
const weights = toWeights(table);
const value = 1_000_000_000n;
const amountFor = (rows: readonly RowName[]): bigint =>
  creditForRows(weights, rows, value, "initial");

void describe("limit series", () => {
  void it("steps are contiguous and cover the whole horizon", () => {
    const from = fromNewYork(thursday, 10 * 3600);
    const steps = limitSeries(calendar, amountFor, from, 3 * 86400);
    assert.equal(steps[0]?.from, from);
    assert.equal(steps.at(-1)?.to, from + 3 * 86400);
    for (const [index, step] of steps.entries()) {
      assert.equal(step.from, steps[index - 1]?.to ?? from);
    }
  });

  void it("friday into the weekend: the fall starts in the PRE window", () => {
    const friday = thursday + 1;
    const from = fromNewYork(friday, 10 * 3600);
    const steps = limitSeries(calendar, amountFor, from, 3 * 86400);
    const weekendStart = fromNewYork(friday, 20 * 3600);
    const at = (ts: number): LimitStep | undefined =>
      steps.find((step) => step.from <= ts && ts < step.to);
    const preStart = weekendStart - PRE_WINDOW_SECONDS;
    assert.equal(at(preStart)?.from, preStart);
    assert.ok((at(preStart)?.amount ?? 0n) < (at(preStart - 1)?.amount ?? 0n));
    assert.equal(at(preStart)?.amount, at(weekendStart)?.amount);
  });

  void it("a stretch the calendar does not cover has no amount, never OPEN", () => {
    const short: Calendar = { ...calendar, lastDay: thursday };
    const steps = limitSeries(short, amountFor, fromNewYork(thursday, 10 * 3600), 3 * 86400);
    const last = steps.at(-1);
    assert.ok(last);
    assert.equal(last.amount, null);
    assert.equal(last.session, null);
  });
});

void describe("weight lines", () => {
  void it("marks the rows in force, both sides inside the PRE window", () => {
    const state = {
      session: "EXTENDED",
      nextSession: "WEEKEND",
      nextBoundary: 0,
      pre: true,
    } as const;
    const lines = weightLines(weights, value, state);
    assert.deepEqual(
      lines.filter((line) => line.inForce).map((line) => line.row),
      ["EXTENDED", "WEEKEND"],
    );
    assert.equal(lines.length, 5);
  });

  void it("with no calendar answer nothing is in force", () => {
    assert.ok(weightLines(weights, null, null).every((line) => !line.inForce));
  });
});
