import { ROW_NAMES } from "@vigil/client";
import type { Asset } from "@vigil/client";
import type { Metadata } from "next";
import type { ReactNode } from "react";

import calendar from "../../../tests/fixtures/calendar/nyse-2026-12_2027-12.json";
import { riskParams } from "../../lib/risk-params.ts";
import { ReceiptList } from "../../components/risk/receipt-list.tsx";
import { fetchAssets, fetchPool } from "../../lib/chain.ts";
import { formatBps, formatTokens, formatUsd, shortAddress } from "../../lib/format.ts";
import { readReceipts } from "../../lib/receipts.ts";
import { toWeights } from "../../lib/weights.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Risk" };

const hexOf = (bytes: Uint8Array): string => Buffer.from(bytes).toString("hex");

/** Initial over maintenance weight of the first size tier, one cell per row of the table. */
function WeightCells({ weights }: { readonly weights: Asset["weights"] }): ReactNode {
  return ROW_NAMES.map((name, index) => {
    const tier = weights.rows[index]?.tiers[0];
    return (
      <td key={name} className="figures">
        {tier === undefined ? "n/a" : formatBps(tier.initial)}
        <br />
        <span className="muted">{tier === undefined ? "n/a" : formatBps(tier.maintenance)}</span>
      </td>
    );
  });
}

export default async function Risk(): Promise<ReactNode> {
  const params = riskParams.hashed;
  const [{ account: pool }, onChain, receipts] = await Promise.all([
    fetchPool(),
    fetchAssets(params.assets.map((asset) => asset.mint)),
    readReceipts(),
  ]);
  const assets = params.assets.map((asset, index) => ({
    ...asset,
    chain: onChain[index]?.account ?? null,
  }));
  const listed = assets.flatMap((asset) =>
    asset.listed === "true" && asset.weight_table !== undefined
      ? [{ ...asset, weights: asset.chain?.weights ?? toWeights(asset.weight_table) }]
      : [],
  );
  const refused = assets.filter((asset) => asset.listed !== "true");
  const today = new Date().toISOString().slice(0, 10);
  const upcoming = (days: readonly string[]): string =>
    days
      .filter((day) => day >= today)
      .slice(0, 5)
      .join(", ") || "None left in the calendar";
  const [small, large] = params.size_thresholds_usd.map((micro) => formatUsd(BigInt(micro)));

  let chainVersion = "No pool to compare with";
  if (pool !== null) {
    chainVersion =
      pool.riskParamsVersion === params.params_version &&
      hexOf(pool.riskParamsHash) === riskParams.hash.hex
        ? "Matches the pool"
        : `The pool holds version ${String(pool.riskParamsVersion)}`;
  }

  return (
    <>
      <h1>Risk</h1>
      {pool === null && (
        <p className="error">
          No pool found. What follows is Vigil&apos;s risk calibration, not a live account.
        </p>
      )}
      <section>
        <h2>Parameters</h2>
        <dl>
          <dt>Version</dt>
          <dd>
            {params.params_version}
            {pool !== null && pool.riskParamsVersion === params.params_version
              ? ", the one the pool holds"
              : ""}
          </dd>
          <dt>Calibrated on</dt>
          <dd>{params.calibration_date}</dd>
          <dt>Confidence levels</dt>
          <dd>
            Maintenance {formatBps(params.levels_bps.maintenance)}, initial{" "}
            {formatBps(params.levels_bps.initial)}
          </dd>
          <dt>Size tiers</dt>
          <dd>
            Up to {small}, up to {large}, and above
          </dd>
          <dt>Fingerprint</dt>
          <dd title={riskParams.hash.hex}>{shortAddress(riskParams.hash.hex)}</dd>
          <dt>Pool check</dt>
          <dd>{chainVersion}</dd>
        </dl>
        <p>
          <a href={"/receipts/risk-calibration"}>Calibration method</a>
          {" · "}
          <a href={"/receipts/backtest"}>Backtest</a>
        </p>
      </section>

      <section>
        <h2>Accepted collateral</h2>
        <p>
          Initial weight above, maintenance below. Smallest size tier, no hedge. Initial limits
          borrowing. Maintenance triggers liquidation.
        </p>
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Token</th>
                <th>Issuer</th>
                {ROW_NAMES.map((name) => (
                  <th key={name}>{name}</th>
                ))}
                {pool !== null && (
                  <>
                    <th>Cap</th>
                    <th>Escrowed</th>
                  </>
                )}
              </tr>
            </thead>
            <tbody>
              {listed.map((asset) => (
                <tr key={asset.mint}>
                  <th scope="row" title={asset.mint}>
                    {asset.token}
                  </th>
                  <td>{asset.issuer}</td>
                  <WeightCells weights={asset.weights} />
                  {pool !== null && (
                    <>
                      <td className="figures">
                        {asset.chain === null
                          ? "not on chain"
                          : formatTokens(asset.chain.capRaw, asset.chain.decimals)}
                      </td>
                      <td className="figures">
                        {asset.chain === null
                          ? "not on chain"
                          : formatTokens(asset.chain.totalEscrowedRaw, asset.chain.decimals)}
                      </td>
                    </>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      <section>
        <h2>Refused collateral</h2>
        {refused.length === 0 ? (
          <p>No calibrated token is refused.</p>
        ) : (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Token</th>
                  <th>Issuer</th>
                  <th>Reason</th>
                </tr>
              </thead>
              <tbody>
                {refused.map((asset) => (
                  <tr key={asset.mint}>
                    <th scope="row" title={asset.mint}>
                      {asset.token}
                    </th>
                    <td>{asset.issuer}</td>
                    <td>{asset.listing_reason}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <section>
        <h2>Calendar</h2>
        <dl>
          <dt>Covers</dt>
          <dd>
            {calendar.first_day} to {calendar.last_day}, {calendar.timezone}
          </dd>
          <dt>Next full closures</dt>
          <dd>{upcoming(calendar.full_closures)}</dd>
          <dt>Next early closes ({calendar.early_close_et} ET)</dt>
          <dd>{upcoming(calendar.early_closes)}</dd>
        </dl>
      </section>

      <section>
        <h2>Proven and not proven</h2>
        <p>
          Proven means a real run checked it. Nothing is a mainnet claim unless its line says so.
        </p>
        <ReceiptList receipts={receipts} />
      </section>
    </>
  );
}
