import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { liveIdle, livePhase, liveStep } from "../lib/live.ts";
import type { LiveState } from "../lib/live.ts";

void describe("a panel's repeated read", () => {
  const first = liveStep(liveIdle<number>(), { type: "start" });
  const shown = liveStep(first, { type: "done", value: 41, at: 1_000 });

  void it("draws a skeleton only before the first value", () => {
    assert.equal(livePhase(liveIdle()), "first-load");
    assert.equal(livePhase(first), "first-load");
    assert.equal(livePhase(shown), "ready");
  });

  void it("keeps the last figures on screen while it reads again", () => {
    const again = liveStep(shown, { type: "start" });
    assert.equal(again.value, 41);
    assert.equal(again.readAt, 1_000);
    assert.equal(livePhase(again), "refreshing");
    const updated: LiveState<number> = liveStep(again, { type: "done", value: 42, at: 2_000 });
    assert.deepEqual(updated, { value: 42, refreshing: false, error: null, readAt: 2_000 });
  });

  void it("keeps them when a later read fails, and says so", () => {
    const failed = liveStep(liveStep(shown, { type: "start" }), { type: "failed", message: "429" });
    assert.equal(failed.value, 41);
    assert.equal(failed.error, "429");
    assert.equal(livePhase(failed), "stale");
    assert.equal(livePhase(liveStep(failed, { type: "start" })), "refreshing");
    assert.equal(liveStep(failed, { type: "done", value: 43, at: 3_000 }).error, null);
  });

  void it("says the figures are not available when the first read fails", () => {
    const failed = liveStep(first, { type: "failed", message: "down" });
    assert.equal(livePhase(failed), "unavailable");
  });

  void it("forgets another wallet's figures", () => {
    assert.deepEqual(liveStep(shown, { type: "reset" }), liveIdle());
  });
});
