/** What the buying-power clock reads, whoever's wallet is connected. */

import { address, fetchEncodedAccount } from "@solana/kit";
import type { Address } from "@solana/kit";
import { PROGRAM_ID, decodeCalendar, deriveCalendar, sessionState } from "@vigil/client";
import type { Asset, Calendar, Session } from "@vigil/client";
import { cache } from "react";

import riskParams from "../../risk/out/risk-params.json";
import calendarFile from "../../tests/fixtures/calendar/nyse-2026-12_2027-12.json";
import { fetchAssets, fetchPool, rpc } from "./chain.ts";
import { toWeights } from "./weights.ts";

export interface ClockAsset {
  readonly mint: string;
  readonly token: string;
  readonly issuer: string;
  readonly weights: Asset["weights"];
  /** Where the weights were read. */
  readonly source: "chain" | "risk-params";
}

export type ClockSource =
  | {
      readonly status: "ok";
      readonly calendar: Calendar;
      readonly calendarSource: "chain" | "repository";
      readonly assets: readonly ClockAsset[];
      readonly poolDeployed: boolean;
    }
  | { readonly status: "unavailable"; readonly reason: string };

const dayOf = (date: string): number => Date.parse(date) / 86_400_000;

/** The calendar the repository ships: what `init_calendar` is meant to be given. */
function repositoryCalendar(): Calendar {
  return {
    firstDay: dayOf(calendarFile.first_day),
    lastDay: dayOf(calendarFile.last_day),
    closures: calendarFile.full_closures.map(dayOf),
    earlyCloses: calendarFile.early_closes.map(dayOf),
  };
}

const listed = riskParams.hashed.assets.flatMap((asset) =>
  asset.listed === "true" && asset.weight_table !== undefined
    ? [{ mint: asset.mint, token: asset.token, issuer: asset.issuer, table: asset.weight_table }]
    : [],
);

async function read(): Promise<ClockSource> {
  const { account: pool, address: poolAddress } = await fetchPool();
  if (pool === null) {
    // No pool on this cluster: the repository's calendar and calibration, and the page says so.
    return {
      status: "ok",
      calendar: repositoryCalendar(),
      calendarSource: "repository",
      poolDeployed: false,
      assets: listed.map(({ mint, token, issuer, table }) => ({
        mint,
        token,
        issuer,
        weights: toWeights(table),
        source: "risk-params",
      })),
    };
  }
  const calendarAddress = (await deriveCalendar(PROGRAM_ID as Address, poolAddress)).address;
  const [calendar, onChain] = await Promise.all([
    fetchEncodedAccount(rpc(), calendarAddress),
    fetchAssets(listed.map((asset) => asset.mint)),
  ]);
  if (!calendar.exists || calendar.programAddress !== address(PROGRAM_ID)) {
    return { status: "unavailable", reason: "The pool has no calendar account." };
  }
  return {
    status: "ok",
    calendar: decodeCalendar(calendar.data),
    calendarSource: "chain",
    poolDeployed: true,
    assets: listed.flatMap(({ mint, token, issuer }, index) => {
      const account = onChain[index]?.account;
      return account
        ? [{ mint, token, issuer, weights: account.weights, source: "chain" as const }]
        : [];
    }),
  };
}

/** One read per request. A failed read is shown as such, never replaced by the repository's files. */
export const loadClock = cache(async (): Promise<ClockSource> => {
  try {
    return await read();
  } catch (error: unknown) {
    return { status: "unavailable", reason: `The chain could not be read. ${String(error)}` };
  }
});

export type Theme = "light" | "dark";

/** Cream while the sale of the token has a daytime market, ink at night, on closed days and when unknown. */
export const themeFor = (session: Session | undefined): Theme =>
  session === "OPEN" || session === "EXTENDED" ? "light" : "dark";

export const themeAt = (source: ClockSource, ts: number): Theme =>
  themeFor(source.status === "ok" ? sessionState(source.calendar, ts)?.session : undefined);
