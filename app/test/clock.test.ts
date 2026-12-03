import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { dayNumber, fromNewYork } from "@vigil/client";
import type { Calendar, SessionState } from "@vigil/client";

import { simulatedCards } from "../components/clock/cards.ts";
import { nextChange } from "../components/clock/next-change.ts";
import { segmentsOfDay } from "../components/clock/segments.ts";
import { mascotState } from "../components/mascot/state.ts";
import { toWeights } from "../lib/weights.ts";
import riskParams from "../../risk/out/risk-params.json" with { type: "json" };

const calendar: Calendar = {
  firstDay: dayNumber(2026, 12, 1),
  lastDay: dayNumber(2027, 12, 31),
  closures: [],
  earlyCloses: [],
};
const thursday = dayNumber(2026, 12, 3);

void describe("clock home", () => {
  void it("a trading day is cut at its session boundaries, with no gap", () => {
    const segments = segmentsOfDay(calendar, thursday);
    assert.deepEqual(
      segments.map((s) => s.session),
      ["NIGHT", "EXTENDED", "OPEN", "EXTENDED", "NIGHT"],
    );
    for (const [index, segment] of segments.entries()) {
      assert.equal(segment.from, segments[index - 1]?.to ?? fromNewYork(thursday, 0));
    }
  });

  void it("quiet boundaries are skipped and a fall applies from the PRE window", () => {
    const change = nextChange(calendar, fromNewYork(thursday, 10 * 3600), (session) =>
      session === "WEEKEND" ? 80n : 90n,
    );
    const fridayEvening = fromNewYork(thursday + 1, 20 * 3600);
    assert.equal(change?.to, "WEEKEND");
    assert.equal(change.at, fridayEvening);
    assert.equal(change.appliesFrom, fridayEvening - 900);
  });

  void it("a figure that never moves has no next change", () => {
    assert.equal(
      nextChange(calendar, fromNewYork(thursday, 0), () => 1n),
      null,
    );
  });

  void it("an unknown session or an uncovered account wins over a pleasant face", () => {
    assert.equal(mascotState(null, true, "uncovered"), "neutral");
    assert.equal(mascotState("OPEN", true, "uncovered"), "worried");
    assert.equal(mascotState("WEEKEND", false, "no-wallet"), "asleep");
  });

  void it("inside the PRE window, now already counts the lower of both sessions", () => {
    const table = riskParams.hashed.assets.find((asset) => asset.token === "AAPLx")?.weight_table;
    assert.ok(table);
    const friday: SessionState = {
      session: "EXTENDED",
      nextSession: "WEEKEND",
      nextBoundary: 0,
      pre: true,
    };
    const [now, tonight, weekend] = simulatedCards(
      toWeights(table),
      1_000_000_000n,
      friday,
      "WEEKEND",
    );
    assert.equal(now?.amount, weekend?.amount);
    assert.equal(tonight?.amount, weekend?.amount);
    assert.equal(simulatedCards(toWeights(table), null, friday, null)[0]?.amount, null);
  });
});
