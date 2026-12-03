import { ROW_NAMES } from "@vigil/client";
import type { Asset } from "@vigil/client";
import type { Metadata } from "next";
import type { ReactNode } from "react";

import calendar from "../../../tests/fixtures/calendar/nyse-2026-12_2027-12.json";
import riskParams from "../../../risk/out/risk-params.json";
import { ReceiptList } from "../../components/risk/receipt-list.tsx";
import { fetchAssets, fetchPool } from "../../lib/chain.ts";
import { formatBps, formatUsd, shortAddress } from "../../lib/format.ts";
import { readReceipts } from "../../lib/receipts.ts";
import { repoFile } from "../../lib/repo.ts";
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
      .join(", ") || "none left in the calendar";
  const [small, large] = params.size_thresholds_usd.map((micro) => formatUsd(BigInt(micro)));

  let chainVersion = "no pool on this cluster to compare with";
  if (pool !== null) {
    chainVersion =
      pool.riskParamsVersion === params.params_version &&
      hexOf(pool.riskParamsHash) === riskParams.hash.hex
        ? "matches the pool"
        : `the pool holds version ${String(pool.riskParamsVersion)}: they differ`;
  }

  return (
    <>
      <h1>Risk</h1>
      {pool === null && (
        <p className="error">
          The program is not deployed on mainnet yet. What follows is the repository&apos;s
          calibration: no figure here is a live account.
        </p>
      )}
      <section>
        <h2>Parameters</h2>
        <dl>
          <dt>Version</dt>
          <dd>{params.params_version}</dd>
          <dt>Calibrated on</dt>
          <dd>{params.calibration_date}</dd>
          <dt>Quantiles</dt>
          <dd>
            maintenance {formatBps(params.levels_bps.maintenance)}, initial{" "}
            {formatBps(params.levels_bps.initial)}
          </dd>
          <dt>Size tiers</dt>
          <dd>
            up to {small}, up to {large}, above
          </dd>
          <dt>Hash</dt>
          <dd title={riskParams.hash.hex}>
            {shortAddress(riskParams.hash.hex)}, {chainVersion}
          </dd>
        </dl>
        <p>
          <a href={repoFile("risk/out/risk-params.json")}>risk-params.json</a>
          {" · "}
          <a href={repoFile("docs/risk-calibration.md")}>calibration method</a>
          {" · "}
          <a href={repoFile("docs/backtest.md")}>backtest</a>
        </p>
      </section>

      <section>
        <h2>Accepted collateral</h2>
        <p>
          Each cell reads initial weight above, maintenance weight below, for the first size tier
          and an unhedged position. Borrowing is limited by the initial weight; liquidation looks at
          the maintenance one.
        </p>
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
                  <th>Cap (token atoms)</th>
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
                    <td className="figures">{asset.chain?.capRaw.toString() ?? "not on chain"}</td>
                    <td className="figures">
                      {asset.chain?.totalEscrowedRaw.toString() ?? "not on chain"}
                    </td>
                  </>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <section>
        <h2>Refused collateral</h2>
        {refused.length === 0 ? (
          <p>No calibrated token is refused.</p>
        ) : (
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
        <p>
          <a href={repoFile("tests/fixtures/calendar/nyse-2026-12_2027-12.json")}>
            calendar file in the repository
          </a>
        </p>
      </section>

      <section>
        <h2>Proven and not proven</h2>
        <p>
          Proven means a table row the receipt marks [E], evidenced by a run. Read the receipt for
          where it ran: none of these lists is a mainnet claim unless its row says so.
        </p>
        <ReceiptList receipts={receipts} />
      </section>
    </>
  );
}
