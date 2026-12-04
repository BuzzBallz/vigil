import riskParams from "../../risk/out/risk-params.json";
import { shortAddress } from "./format.ts";

/** The calibration's name of a mint, or its short address. */
export const tokenOf = (mint: string): string =>
  riskParams.hashed.assets.find((asset) => asset.mint === mint)?.token ?? shortAddress(mint);
