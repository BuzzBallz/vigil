import type { ReactNode } from "react";

import calendar from "../../../tests/fixtures/calendar/nyse-2026-12_2027-12.json";
import riskParams from "../../../risk/out/risk-params.json";
import { fetchAssets, fetchPool } from "../../lib/chain.ts";
import { formatUsdc, shortAddress } from "../../lib/format.ts";
import { readReceipts } from "../../lib/receipts.ts";

export const dynamic = "force-dynamic";

const bps = (value: number | undefined): string =>
  value === undefined ? "n/a" : `${(value / 100).toFixed(2)}%`;

const hexOf = (bytes: Uint8Array): string => Buffer.from(bytes).toString("hex");

export default async function Risk(): Promise<ReactNode> {
  const params = riskParams.hashed;
  const [{ account: pool }, assets, receipts] = await Promise.all([
    fetchPool(),
    fetchAssets(params.assets.map((asset) => asset.mint)),
    readReceipts(),
  ]);
  const today = new Date().toISOString().slice(0, 10);
  const nextClosures = calendar.full_closures.filter((day) => day >= today).slice(0, 5);

  let chainVersion = "pool not deployed here";
  if (pool !== null) {
    chainVersion =
      pool.riskParamsVersion === params.params_version &&
      hexOf(pool.riskParamsHash) === riskParams.hash.hex
        ? "matches the pool"
        : `pool holds version ${String(pool.riskParamsVersion)}: differs`;
  }

  return (
    <>
      <section>
        <h2>Risk parameters</h2>
        <dl>
          <dt>Version</dt>
          <dd>{params.params_version}</dd>
          <dt>Calibrated on</dt>
          <dd>{params.calibration_date}</dd>
          <dt>Quantiles</dt>
          <dd>
            maintenance {bps(params.levels_bps.maintenance)}, initial{" "}
            {bps(params.levels_bps.initial)}
          </dd>
          <dt>Size tiers</dt>
          <dd>
            {params.size_thresholds_usd.map((atoms) => formatUsdc(BigInt(atoms))).join(" / ")} USD
          </dd>
          <dt>Hash</dt>
          <dd>
            {shortAddress(riskParams.hash.hex)} · {chainVersion}
          </dd>
        </dl>
      </section>

      <section>
        <h2>Assets</h2>
        <table>
          <thead>
            <tr>
              <th>Perp</th>
              <th>Token</th>
              <th>Listing</th>
              <th>OPEN weight</th>
              <th>WEEKEND weight</th>
              <th>Cap (raw)</th>
              <th>Escrowed (raw)</th>
            </tr>
          </thead>
          <tbody>
            {params.assets.map((asset, index) => {
              const listed = assets[index]?.account ?? null;
              const row = (name: string): number | undefined =>
                asset.weight_table?.rows.find((candidate) => candidate.row === name)?.tiers[0]
                  ?.maintenance;
              return (
                <tr key={`${asset.perp}-${asset.mint}`}>
                  <td>{asset.perp}</td>
                  <td>{shortAddress(asset.mint)}</td>
                  <td title={asset.listing_reason}>
                    {asset.listed === "true" ? "listed" : "not listed"}
                  </td>
                  <td>{bps(row("OPEN"))}</td>
                  <td>{bps(row("WEEKEND"))}</td>
                  <td>{listed === null ? "not on chain" : listed.capRaw.toString()}</td>
                  <td>{listed === null ? "n/a" : listed.totalEscrowedRaw.toString()}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
        <p className="muted">Weights are the maintenance credit of the first size tier.</p>
      </section>

      <section>
        <h2>Calendar</h2>
        <p className="muted">
          NYSE ({calendar.timezone}), {calendar.first_day} to {calendar.last_day}. Next full
          closures: {nextClosures.join(", ")}. Early close at {calendar.early_close_et} ET.
        </p>
      </section>

      <section>
        <h2>Proven and not proven</h2>
        {receipts.map((receipt) => (
          <details key={receipt.file}>
            <summary>{receipt.title}</summary>
            <p className="muted">{receipt.file}</p>
            <h3>Proven ({receipt.proven.length})</h3>
            <ul>
              {receipt.proven.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
            <h3>Not proven ({receipt.unproven.length})</h3>
            <ul>
              {receipt.unproven.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          </details>
        ))}
      </section>
    </>
  );
}
