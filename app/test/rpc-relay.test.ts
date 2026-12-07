import assert from "node:assert/strict";
import { test } from "node:test";

import { isRelayable } from "../lib/rpc-relay.ts";

void test("relays the reads and the simulation, nothing that sends or scans", () => {
  assert.equal(isRelayable({ jsonrpc: "2.0", id: 1, method: "getAccountInfo", params: [] }), true);
  assert.equal(isRelayable({ method: "simulateTransaction" }), true);
  assert.equal(isRelayable({ method: "sendTransaction" }), false);
  assert.equal(isRelayable({ method: "getProgramAccounts" }), false);
});

void test("refuses a batch or a body that is not a request", () => {
  assert.equal(isRelayable([{ method: "getAccountInfo" }]), false);
  assert.equal(isRelayable(null), false);
  assert.equal(isRelayable({ method: 1 }), false);
});
