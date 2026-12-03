import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { demoAccount } from "../lib/demo.ts";
import { toWeights } from "../lib/weights.ts";
import riskParams from "../../risk/out/risk-params.json" with { type: "json" };

void describe("demo account", () => {
  void it("stays covered over the weekend but can borrow nothing more", () => {
    for (const { token, weight_table: table } of riskParams.hashed.assets) {
      if (table === undefined) continue;
      const account = demoAccount(toWeights(table), {
        session: "OPEN",
        nextSession: "EXTENDED",
        nextBoundary: 0,
        pre: false,
      });
      assert.equal(account.NOW.buyingPower, account.NOW.creditInit - account.NOW.debt, token);
      assert.equal(account.WEEKEND.healthy, account.WEEKEND.creditMaint >= account.WEEKEND.debt);
    }
  });
});
