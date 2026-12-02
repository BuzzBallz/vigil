import { ROW_NAMES } from "@vigil/client";
import type { Asset } from "@vigil/client";

interface RawPair {
  readonly initial: number;
  readonly maintenance: number;
}

/** A weight table as `risk/out/risk-params.json` carries it. */
export interface RawWeightTable {
  readonly rows: readonly {
    readonly row: string;
    readonly hedged: RawPair;
    readonly tiers: readonly RawPair[];
  }[];
  readonly size_thresholds_usd: readonly number[];
}

/** The same table in the shape of an on-chain `Asset`, rows in the program's order. */
export function toWeights(raw: RawWeightTable): Asset["weights"] {
  const [first, second] = raw.size_thresholds_usd;
  if (first === undefined || second === undefined) {
    throw new Error("a weight table has two size thresholds");
  }
  const rows = ROW_NAMES.map((name) => {
    const found = raw.rows.find((candidate) => candidate.row === name);
    const [w0, w1, w2] = found?.tiers ?? [];
    if (found === undefined || w0 === undefined || w1 === undefined || w2 === undefined) {
      throw new Error(`the weight table has no complete ${name} row`);
    }
    return { tiers: [w0, w1, w2] as const, hedged: found.hedged };
  });
  return { sizeThresholdsUsd: [BigInt(first), BigInt(second)], rows };
}
