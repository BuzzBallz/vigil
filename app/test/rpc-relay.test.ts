import assert from "node:assert/strict";
import { test } from "node:test";

import { clientAddress, isRelayable, isSameOrigin, withinRate } from "../lib/rpc-relay.ts";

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

void test("refuses a request for more than a page of accounts", () => {
  const keys = (n: number): string[] => Array.from({ length: n }, () => "k");
  assert.equal(isRelayable({ method: "getMultipleAccounts", params: [keys(100)] }), true);
  assert.equal(isRelayable({ method: "getMultipleAccounts", params: [keys(101)] }), false);
});

void test("an origin must be present and be this site", () => {
  assert.equal(isSameOrigin("https://vigil.app", "vigil.app"), true);
  assert.equal(isSameOrigin(null, "vigil.app"), false);
  assert.equal(isSameOrigin("https://evil.example", "vigil.app"), false);
  assert.equal(isSameOrigin("not a url", "vigil.app"), false);
});

void test("120 requests a minute per client", () => {
  const start = 1_000_000;
  for (let i = 0; i < 120; i++) {
    assert.equal(withinRate("a", start + i), true);
  }
  assert.equal(withinRate("a", start + 200), false);
  assert.equal(withinRate("b", start + 200), true);
  assert.equal(withinRate("a", start + 61_000), true);
});

void test("a flood of new clients does not reset the others", () => {
  const start = 5_000_000;
  for (let i = 0; i < 120; i++) {
    withinRate("steady", start + i);
  }
  for (let i = 0; i < 10_050; i++) {
    withinRate(`flood-${String(i)}`, start + 1_000 + i);
    withinRate("steady", start + 1_000 + i);
  }
  assert.equal(withinRate("steady", start + 20_000), false);
});

void test("the client address is the proxy's, not the first the caller wrote", () => {
  assert.equal(
    clientAddress(new Headers({ "x-real-ip": "1.1.1.1", "x-forwarded-for": "9.9.9.9" })),
    "1.1.1.1",
  );
  assert.equal(clientAddress(new Headers({ "x-forwarded-for": "9.9.9.9, 2.2.2.2" })), "2.2.2.2");
  assert.equal(clientAddress(new Headers()), "unknown");
});
