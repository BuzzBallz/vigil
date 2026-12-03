import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { typedEgg, WORDS } from "../components/mascot/eggs.ts";
import { dozes, mascotState } from "../components/mascot/state.ts";

void describe("character", () => {
  void it("takes a pose for each moment", () => {
    assert.equal(mascotState("OPEN", false, "no-wallet"), "relaxed");
    assert.equal(mascotState("EXTENDED", false, "no-wallet"), "coffee");
    assert.equal(mascotState("NIGHT", false, "no-wallet"), "lamp");
    assert.equal(mascotState("WEEKEND", false, "no-wallet"), "asleep");
    assert.equal(mascotState("WEEKEND", false, "covered"), "lamp");
    assert.equal(mascotState("OPEN", false, "nothing"), "asleep");
  });

  void it("never sleeps through a warning", () => {
    assert.equal(mascotState("WEEKEND", false, "uncovered"), "worried");
    assert.equal(mascotState("WEEKEND", true, "no-wallet"), "alert");
    assert.equal(dozes("worried") || dozes("alert") || dozes("neutral"), false);
  });

  void it("answers a secret word at the end of what was typed", () => {
    assert.equal(typedEgg("xxgm"), WORDS["gm"]);
    assert.equal(typedEgg("coffee"), WORDS["coffee"]);
    assert.equal(typedEgg("gmx"), null);
  });
});
