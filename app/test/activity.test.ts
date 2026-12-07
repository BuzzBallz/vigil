import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  activityStep,
  describeTransactionError,
  explainFailure,
  inFlight,
} from "../lib/activity.ts";
import type { ActivityEntry } from "../lib/activity.ts";

const entry = (id: number, state: ActivityEntry["state"]): ActivityEntry => ({
  id,
  at: id * 1_000,
  step: "Borrow",
  detail: "0.4 USDC",
  state,
  signature: null,
  note: null,
});

void describe("the session's activity", () => {
  void it("lists the newest step first and updates one in place", () => {
    const two = activityStep(activityStep([], { type: "add", entry: entry(1, "wallet") }), {
      type: "add",
      entry: entry(2, "preparing"),
    });
    assert.deepEqual(
      two.map((item) => item.id),
      [2, 1],
    );
    const sent = activityStep(two, {
      type: "update",
      id: 1,
      change: { state: "sent", signature: "5ULS" },
    });
    assert.deepEqual(sent[1], { ...entry(1, "sent"), signature: "5ULS" });
    assert.equal(sent[0], two[0]);
  });

  void it("knows a step is still on its way", () => {
    assert.equal(inFlight([entry(1, "confirmed"), entry(2, "failed"), entry(3, "demo")]), false);
    assert.equal(inFlight([entry(1, "confirmed"), entry(2, "sent")]), true);
    assert.equal(inFlight([entry(1, "wallet")]), true);
  });
});

void describe("why a step failed", () => {
  void it("names a Vigil error from the simulation's logs", () => {
    const logs =
      "The simulation refused it: Program log: Instruction: Borrow | Program log: AnchorError occurred. Error Code: NotAllowlisted. Error Number: 6034. Error Message: The owner is not on the pool's allowlist. | Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY consumed 9214 of 400000 compute units | Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY failed: custom program error: 0x1792";
    assert.equal(
      explainFailure(new Error(logs)),
      "NotAllowlisted (6034): The owner is not on the pool's allowlist",
    );
  });

  void it("names it from the raw code when the log line is cut", () => {
    assert.equal(
      explainFailure(
        "The simulation refused it: Program BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY failed: custom program error: 0x1792",
      ),
      "NotAllowlisted (6034)",
    );
  });

  void it("does not put a Vigil name on another program's code", () => {
    assert.equal(
      explainFailure(
        "The simulation refused it: Program EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih failed: custom program error: 0x1792",
      ),
      "Program Etrn…jWih refused: error 6034",
    );
  });

  void it("keeps a wallet's own words, without the Error prefix", () => {
    assert.equal(
      explainFailure(new Error("User rejected the request.")),
      "User rejected the request.",
    );
    assert.equal(
      explainFailure("Error: the size has at most 3 decimals"),
      "the size has at most 3 decimals",
    );
    assert.equal(explainFailure("x".repeat(400)).length, 220);
  });

  void it("reads the error of a transaction that landed and failed", () => {
    assert.equal(
      describeTransactionError({ InstructionError: [1n, { Custom: 6034 }] }),
      "instruction 1, custom error 6034 (NotAllowlisted in Vigil's errors)",
    );
    assert.equal(
      describeTransactionError({ InstructionError: [0, { Custom: 1 }] }),
      "instruction 0, custom error 1",
    );
    assert.equal(
      describeTransactionError({ InstructionError: [2, "ComputationalBudgetExceeded"] }),
      "instruction 2, ComputationalBudgetExceeded",
    );
    assert.equal(describeTransactionError("BlockhashNotFound"), "BlockhashNotFound");
  });
});
