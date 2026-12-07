import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { provenRows, readReceipts, unprovenItems } from "../lib/receipts.ts";

const RECEIPT = `# Title
| What | Status |
|---|---|
| **Escrow** of \`mint\` | [E] unit |
| Mainnet | [I] |

## What is not proven

- **Nothing** on mainnet:
  - fees,
  - costs.
- One position
  only, see [the note](x.md).

## Files
- not an item
`.split("\n");

void describe("receipts", () => {
  void it("keeps the evidenced rows, without Markdown marks", () => {
    assert.deepEqual(provenRows(RECEIPT), ["Escrow of mint"]);
  });

  void it("counts [E] on headings and bullets too, without code names", () => {
    assert.deepEqual(
      provenRows([
        "## Size and rent [E]",
        "### The scenario (`tests/x.rs::run`) [E]",
        "- [E] A hedge opens",
        "- A hedge closes [E]",
        "## Not marked",
        "- plain bullet",
      ]),
      ["Size and rent", "The scenario", "A hedge opens", "A hedge closes"],
    );
  });

  void it("reads the unproven bullets, nested and wrapped lines included", () => {
    assert.deepEqual(unprovenItems(RECEIPT), [
      "Nothing on mainnet: · fees, · costs.",
      "One position only, see the note.",
    ]);
  });

  void it("starts a sentence with a capital, unless it opens on a code name", () => {
    assert.deepEqual(
      unprovenItems(["## Not proven", "- fees are unmeasured", "- `lend` on mainnet"]),
      ["Fees are unmeasured", "lend on mainnet"],
    );
  });

  void it("finds an unproven section in every listed receipt", async () => {
    for (const receipt of await readReceipts()) {
      assert.ok(receipt.unproven.length > 0, receipt.file);
    }
  });
});
