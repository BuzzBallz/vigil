import { getBase64Encoder } from "@solana/kit";
import { describe, expect, it } from "vitest";

import {
  EventDecodeError,
  decodeHedgeRebalanced,
  decodeLiquidated,
  hedgeRebalancedEvents,
  liquidatedEvents,
  liquidationCap,
  parseLogs,
} from "../liquidator/events.ts";
import { notATrim } from "../liquidator/account.ts";
import type { LiquidatedEvent } from "../liquidator/events.ts";
import { estimateProfit, saleCost, valueOfSeized } from "../liquidator/plan.ts";
import {
  DESK_KEEPER,
  PROGRAM,
  SPL_TOKEN,
  encodeLiquidated,
  eventLine,
  key,
  recordedCall,
  seizure,
} from "./liquidator-world.ts";

const fixtureEvent = (): Uint8Array => {
  const [base64] = recordedCall("liquidate").events_base64;
  if (base64 === undefined) throw new Error("no event in the fixture");
  return Uint8Array.from(getBase64Encoder().encode(base64));
};

describe("Liquidated: the event the program emitted in the LiteSVM fixture", () => {
  it("decodes to the recorded call's numbers", () => {
    const event = decodeLiquidated(fixtureEvent());
    expect(event).toMatchObject({
      marginAccount: "6MJ6nDAx1HZ29y5mdtyBvi4Letir8vuky9XAnpkobiGr",
      liquidator: DESK_KEEPER,
      mint: "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB",
      repay: 1_000_000_000n,
      received: 1_000_000_000n,
      cap: 9_852_216_749n,
      restoresInitial: false,
      seized: 1_015_000_000n,
      positionAfter: 8_985_000_000n,
      priceMaint: 100_000_000n,
      multiplier: 1_000_000_000_000n,
      debtBefore: 10_255_437_500n,
      debtAfter: 9_255_437_500n,
      maintMarginBefore: -1_755_437_500n,
      maintMarginAfter: -1_618_187_500n,
      initialExcessBefore: -2_255_437_500n,
      initialExcessAfter: -2_067_437_500n,
    });
  });

  it("re-encodes byte for byte (the test encoder is the program's layout)", () => {
    const bytes = fixtureEvent();
    expect(Buffer.from(encodeLiquidated(decodeLiquidated(bytes))).equals(Buffer.from(bytes))).toBe(
      true,
    );
  });

  it("agrees with the seizure formula and with the cap that buys the whole position", () => {
    const event = decodeLiquidated(fixtureEvent());
    expect(seizure(event.repay, 150n, 8, event.priceMaint, event.multiplier)).toBe(event.seized);
    // restores_initial false: the cap is ceil(q · C / A), the repayment that buys all 100 TSLAx.
    const q = event.seized + event.positionAfter;
    const a = (10_000n + 150n) * 10n ** 8n * 10n ** 12n;
    const c = 10_000n * event.priceMaint * event.multiplier;
    expect((q * c + a - 1n) / a).toBe(event.cap);
    expect(seizure(event.cap, 150n, 8, event.priceMaint, event.multiplier)).toBe(q);
    expect(seizure(event.cap - 1n, 150n, 8, event.priceMaint, event.multiplier)).toBeLessThan(q);
  });

  it("refuses a payload of the wrong length or discriminator", () => {
    const bytes = fixtureEvent();
    expect(() => decodeLiquidated(bytes.subarray(0, 208))).toThrow(EventDecodeError);
    const wrong = Uint8Array.from(bytes);
    wrong[0] = 0;
    expect(() => decodeLiquidated(wrong)).toThrow(/discriminator/);
  });
});

describe("Liquidated: the scenario of docs/recovery.md", () => {
  // "The scenario's numbers": cap 8,645.646941 USDC; seized 87.75331645 TSLAx (cap × 1.015 at $100).
  const cap = 8_645_646_941n;
  const price = 100_000_000n;
  const multiplier = 10n ** 12n;
  const seized = seizure(cap, 150n, 8, price, multiplier);
  const event: LiquidatedEvent = {
    marginAccount: key(1),
    liquidator: key(2),
    mint: key(3),
    repay: cap,
    received: cap,
    cap,
    restoresInitial: true,
    seized,
    positionAfter: 10_000_000_000n - seized,
    priceMaint: price,
    multiplier,
    debtBefore: 11_593_637_500n,
    debtAfter: 11_593_637_500n - cap,
    maintMarginBefore: -1n,
    maintMarginAfter: 0n,
    initialExcessBefore: -2n,
    initialExcessAfter: 7_207_167n,
  };

  it("seizes 87.75331645 TSLAx for the cap", () => {
    expect(seized).toBe(8_775_331_645n);
    expect(event.positionAfter).toBe(1_224_668_355n); // 12.24668355 TSLAx left
  });

  it("round-trips through the program's encoding", () => {
    expect(decodeLiquidated(encodeLiquidated(event))).toEqual(event);
  });

  it("is worth the repayment plus the 1.5% bonus at the program's valuation", () => {
    expect(valueOfSeized(event, 8)).toBe(8_775_331_645n);
    const profit = estimateProfit({ event, decimals: 8, saleCost: 0n, networkFee: 0n });
    expect(profit.profit).toBe(129_684_704n); // 129.684704 USDC before costs
    const withCosts = estimateProfit({
      event,
      decimals: 8,
      saleCost: saleCost(valueOfSeized(event, 8), 50n),
      networkFee: 1_000n,
    });
    // 0.5% of 8,775.331645 = 43.876658225, rounded up to 43.876659.
    expect(withCosts.saleCost).toBe(43_876_659n);
    expect(withCosts.profit).toBe(129_684_704n - 43_876_659n - 1_000n);
  });
});

describe("logs: attribution to the program that wrote each line", () => {
  const event = decodeLiquidated(fixtureEvent());

  it("finds the event and the cap line of the Vigil program only", () => {
    const logs = [
      "Program ComputeBudget111111111111111111111111111111 invoke [1]",
      "Program ComputeBudget111111111111111111111111111111 success",
      `Program ${PROGRAM} invoke [1]`,
      "Program log: Instruction: Liquidate",
      `Program ${SPL_TOKEN} invoke [2]`,
      "Program log: liquidation cap 5",
      eventLine({ ...event, repay: 1n }),
      `Program ${SPL_TOKEN} success`,
      "Program log: liquidation cap 77",
      eventLine(event),
      `Program ${PROGRAM} success`,
    ];
    const parsed = parseLogs(logs);
    expect(liquidationCap(parsed, PROGRAM)).toBe(77n);
    expect(liquidatedEvents(parsed, PROGRAM)).toEqual([event]);
    expect(parsed.failed).toEqual([]);
  });

  it("records failed invocations with their parent, and a truncated log", () => {
    const parsed = parseLogs([
      `Program ${PROGRAM} invoke [1]`,
      `Program ${SPL_TOKEN} invoke [2]`,
      `Program ${SPL_TOKEN} failed: custom program error: 0x1`,
      `Program ${PROGRAM} failed: custom program error: 0x1`,
      "Log truncated",
    ]);
    expect(parsed.failed).toEqual([
      { program: SPL_TOKEN, parent: PROGRAM },
      { program: PROGRAM, parent: null },
    ]);
    expect(parsed.truncated).toBe(true);
    expect(liquidationCap(parsed, PROGRAM)).toBeNull();
  });

  it("ignores a cap that does not fit a u64", () => {
    const parsed = parseLogs([
      `Program ${PROGRAM} invoke [1]`,
      `Program log: liquidation cap ${(2n ** 64n).toString()}`,
    ]);
    expect(liquidationCap(parsed, PROGRAM)).toBeNull();
  });
});

describe("HedgeRebalanced: the program's event on mainnet's state", () => {
  // The rebalance_hedge a keeper or the bot's trim would send on Monday 7 Dec once TSLAx's weights
  // are lowered (tools/vigil-cli/tests/mainnet_monday.rs, the Sunday snapshot moved to the open):
  // the program opens a 26-lot short and lends 1.061519 USDC of margin.
  const GROW =
    "qEUf9mvhIe5+x8JBd0rPHf/f7TERLgGHLK8ZJ4udR7qqq8u6NcMiQBZlIYAuFyaLRDKwE5aT9JKC3/XWne1w66sYCIAsK+5eB+uMv9nsZ5p8+HkiRajXM2HpgjIXsPHUtPEXmWRcUCYAAAAAAAAAABoAAAAAAAAAGgAAAAAAAAAaAAAAAAAAADqBpQAAAAAAUILdGAAAAADJoAAAAAAAAAAAAAAAAAAAoPGkAAAAAAAAAAAAAAAAAC2CEAAAAAAAXGE+AAAAAADrk04AAAAAACWNKQAAAAAAJY0pAAAAAACT3DEAAAAAAJl1OAAAAAAAjzIQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB";
  const bytes = Uint8Array.from(Buffer.from(GROW, "base64"));

  it("decodes the lots and the margin the program reports", () => {
    expect(decodeHedgeRebalanced(bytes)).toMatchObject({
      marginAccount: "9Xu3BZn4i5NJ8iujShpUctrVGNcwS4pteWsKXMpNmGjH",
      lotsBefore: 0n,
      lotsTarget: 26n,
      lotsAfter: 26n,
      marginAdded: 1_061_519n,
      marginReturned: 0n,
    });
  });

  it("refuses a payload of the wrong length or discriminator", () => {
    expect(() => decodeHedgeRebalanced(bytes.subarray(0, 266))).toThrow(EventDecodeError);
    const wrong = Uint8Array.from(bytes);
    wrong[0] = 0;
    expect(() => decodeHedgeRebalanced(wrong)).toThrow(EventDecodeError);
  });

  it("is found in the program's logs and judged not a trim", () => {
    const logs = [
      `Program ${PROGRAM} invoke [1]`,
      `Program data: ${GROW}`,
      `Program ${PROGRAM} success`,
    ];
    expect(hedgeRebalancedEvents(parseLogs(logs), PROGRAM)).toHaveLength(1);
    expect(notATrim(logs, PROGRAM)).toMatch(/short 0 -> 26 lots, margin lent 1061519 atoms/);
    // The same event from another program is not the program's.
    const foreign = [
      `Program 11111111111111111111111111111111 invoke [1]`,
      `Program data: ${GROW}`,
    ];
    expect(hedgeRebalancedEvents(parseLogs(foreign), PROGRAM)).toHaveLength(0);
    expect(notATrim(foreign, PROGRAM)).toMatch(/no HedgeRebalanced event/);
  });

  it("a shrink that lends nothing is a trim", () => {
    const shrink = Uint8Array.from(bytes);
    const view = new DataView(shrink.buffer);
    view.setBigUint64(104, 14n, true);
    view.setBigUint64(112, 6n, true);
    view.setBigUint64(120, 6n, true);
    view.setBigUint64(104 + 17 * 8, 0n, true);
    const line = `Program data: ${Buffer.from(shrink).toString("base64")}`;
    expect(notATrim([`Program ${PROGRAM} invoke [1]`, line], PROGRAM)).toBeNull();
  });
});
