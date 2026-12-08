import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { DEFAULT_VIEW, VIEW_COOKIE, viewCookie, viewOf } from "../lib/view.ts";

void describe("the demo and mainnet views", () => {
  void it("keeps a saved choice and falls back for anything else", () => {
    assert.equal(viewOf("demo", "mainnet"), "demo");
    assert.equal(viewOf("mainnet", "demo"), "mainnet");
    assert.equal(viewOf(undefined, "mainnet"), "mainnet");
    assert.equal(viewOf("", "demo"), "demo");
    assert.equal(viewOf("Mainnet", "demo"), "demo");
    assert.equal(viewOf("demo; path=/", "mainnet"), "mainnet");
  });

  void it("opens on the demo unless the deployment sets NEXT_PUBLIC_DEMO_DATA=0", () => {
    const expected = process.env["NEXT_PUBLIC_DEMO_DATA"] === "0" ? "mainnet" : "demo";
    assert.equal(DEFAULT_VIEW, expected);
    assert.equal(viewOf(undefined), expected);
  });

  void it("writes a cookie the server reads back as the same view", () => {
    for (const view of ["demo", "mainnet"] as const) {
      const [pair] = viewCookie(view).split(";");
      assert.equal(pair, `${VIEW_COOKIE}=${view}`);
      assert.equal(viewOf(pair.split("=")[1], view === "demo" ? "mainnet" : "demo"), view);
    }
    assert.match(viewCookie("demo"), /; path=\/; max-age=31536000; samesite=lax$/);
  });
});
