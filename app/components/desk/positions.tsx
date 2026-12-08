import { microUsdPerShare } from "@vigil/client";
import type { Session } from "@vigil/client";
import type { ReactNode } from "react";

import { exposures, totalPnl } from "../../lib/desk-view.ts";
import type { CollateralRow, PerpRow } from "../../lib/desk-view.ts";
import {
  formatBps,
  formatPercentSigned,
  formatTokens,
  formatUsd,
  formatUsdExact,
  formatUsdSigned,
} from "../../lib/format.ts";
import { accountLeverage, formatLeverage, leverageOf } from "../../lib/leverage.ts";
import { formatLots } from "../../lib/phoenix-trader.ts";
import { SESSION_COPY } from "../clock/session-copy.ts";

const sign = (value: bigint): "up" | "down" | undefined =>
  value > 0n ? "up" : value < 0n ? "down" : undefined;

const SkeletonRows = ({ columns }: { readonly columns: number }): ReactNode => (
  <tr aria-hidden="true">
    {Array.from({ length: columns }, (_, index) => (
      <td key={index}>
        <span className="skeleton" style={{ width: index === 0 ? "9ch" : "6ch" }} />
      </td>
    ))}
  </tr>
);

/** The perp positions of the trading account and of the program's hedge, then the collateral. */
export function Positions({
  loadingPerps,
  loadingCollateral,
  updating,
  perps,
  equity,
  marketMax,
  collateral,
  nextSession,
  emptyPerps,
  emptyCollateral,
  hedgeNote,
  demo,
}: {
  /** The very first read of a table is still on its way: a skeleton, once. */
  readonly loadingPerps: boolean;
  readonly loadingCollateral: boolean;
  /** The rows are being read again after a step: they stay, marked. */
  readonly updating: boolean;
  readonly perps: readonly PerpRow[];
  /** Micro-USD backing each account's positions. Null: the account is not there, or not read. */
  readonly equity: { readonly trading: bigint | null; readonly hedge: bigint | null };
  /** The selected market's maximum leverage, shown while the trading account holds nothing. */
  readonly marketMax: bigint | null;
  readonly collateral: readonly CollateralRow[];
  readonly nextSession: Session | null;
  /** What to do next, when a table has no row. */
  readonly emptyPerps: string;
  readonly emptyCollateral: string;
  /** What to say of the program's hedge when no hedge row shows. Null: nothing to say. */
  readonly hedgeNote: string | null;
  readonly demo: boolean;
}): ReactNode {
  const total = totalPnl(perps);
  const next = nextSession === null ? "Next" : SESSION_COPY[nextSession].name;
  const trading =
    equity.trading === null
      ? null
      : accountLeverage({ equity: equity.trading, positions: exposures(perps, "trading") });
  const max = trading?.maxLeverage ?? marketMax;
  return (
    <>
      <div className="desk-head">
        <h2 className="t-title">Perp positions on Phoenix</h2>
        {(trading !== null || perps.length > 0) && (
          <p className="desk-total">
            {trading !== null && equity.trading !== null && (
              <span className="desk-total-part">
                <span className="muted">Trading account leverage</span>{" "}
                <strong className="figures desk-lev">
                  {trading.leverage === null ? "no equity" : formatLeverage(trading.leverage)}
                </strong>
                <span className="muted">
                  {max === null ? "" : ` of ${max.toString()}x max`}, equity{" "}
                </span>
                <span className="figures">{formatUsdExact(equity.trading)}</span>
              </span>
            )}
            {perps.length > 0 && (
              <span className="desk-total-part">
                <span className="muted">
                  Unrealised{total.partial ? " (rows with a mark)" : ""}
                </span>{" "}
                <strong className="figures" data-sign={sign(total.pnl)}>
                  {formatUsdSigned(total.pnl)}
                </strong>
              </span>
            )}
          </p>
        )}
      </div>
      <div
        className="table-wrap desk-table"
        aria-busy={updating}
        data-updating={updating || undefined}
      >
        <table>
          <thead>
            <tr>
              <th scope="col">Market</th>
              <th scope="col">Account</th>
              <th scope="col">Side</th>
              <th scope="col" className="num">
                Size
              </th>
              <th scope="col" className="num">
                Entry
              </th>
              <th scope="col" className="num">
                Mark
              </th>
              <th scope="col" className="num">
                Notional
              </th>
              <th
                scope="col"
                className="num"
                title="Notional at the mark over the account's equity"
              >
                Leverage
              </th>
              <th scope="col" className="num">
                Unrealised PnL
              </th>
            </tr>
          </thead>
          <tbody>
            {loadingPerps ? (
              <SkeletonRows columns={9} />
            ) : perps.length === 0 ? (
              <tr>
                <td colSpan={9} className="desk-empty">
                  {emptyPerps}
                </td>
              </tr>
            ) : (
              perps.map((row) => {
                const { market, value } = row;
                const backing = equity[row.account];
                const leverage =
                  value === null || backing === null ? null : leverageOf(value.notional, backing);
                return (
                  <tr key={row.key}>
                    <th scope="row">
                      {market === null ? `Market ${String(row.assetId)}` : `${market.symbol}-PERP`}
                    </th>
                    <td>{row.account === "trading" ? "Trading" : "Hedge, by the program"}</td>
                    <td>
                      <span className="desk-side" data-side={row.baseLots > 0n ? "long" : "short"}>
                        {row.baseLots > 0n ? "Long" : "Short"}
                      </span>
                    </td>
                    <td className="num figures">
                      {market === null
                        ? `${(row.baseLots < 0n ? -row.baseLots : row.baseLots).toString()} lots`
                        : formatLots(
                            row.baseLots < 0n ? -row.baseLots : row.baseLots,
                            market.baseLotDecimals,
                          )}
                    </td>
                    {value === null || market === null ? (
                      <td colSpan={5} className="desk-unread">
                        This market could not be read on Phoenix: no price is shown.
                      </td>
                    ) : (
                      <>
                        <td className="num figures">
                          {value.entry === null ? "—" : formatUsd(value.entry)}
                        </td>
                        <td className="num figures">
                          {formatUsd(microUsdPerShare(market, market.markTicks))}
                        </td>
                        <td className="num figures">{formatUsdExact(value.notional)}</td>
                        <td className="num figures">
                          <strong className="desk-lev">
                            {backing === null
                              ? "—"
                              : leverage === null
                                ? "no equity"
                                : formatLeverage(leverage)}
                          </strong>
                        </td>
                        <td className="num figures" data-sign={sign(value.pnl)}>
                          {formatUsdSigned(value.pnl)}
                          {value.pnlBps !== null && (
                            <span className="desk-pct"> {formatPercentSigned(value.pnlBps)}</span>
                          )}
                        </td>
                      </>
                    )}
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>

      {hedgeNote !== null && <p className="desk-foot">{hedgeNote}</p>}

      <div className="desk-head desk-second">
        <h2 className="t-title">Collateral in escrow</h2>
      </div>
      <div
        className="table-wrap desk-table"
        aria-busy={updating}
        data-updating={updating || undefined}
      >
        <table>
          <thead>
            <tr>
              <th scope="col">Token</th>
              <th scope="col" className="num">
                Amount
              </th>
              <th scope="col" className="num">
                Value
              </th>
              <th scope="col" className="num">
                Weight now
              </th>
              <th scope="col" className="num">
                {next}
              </th>
              <th scope="col" className="num">
                Counts for
              </th>
              <th scope="col" className="num">
                Hedged
              </th>
            </tr>
          </thead>
          <tbody>
            {loadingCollateral ? (
              <SkeletonRows columns={7} />
            ) : collateral.length === 0 ? (
              <tr>
                <td colSpan={7} className="desk-empty">
                  {emptyCollateral}
                </td>
              </tr>
            ) : (
              collateral.map((row) => (
                <tr key={row.mint}>
                  <th scope="row">{row.token}</th>
                  <td className="num figures">
                    {row.amount === null
                      ? demo
                        ? "held as a value"
                        : "—"
                      : formatTokens(row.amount.raw, row.amount.decimals)}
                  </td>
                  <td className="num figures">{formatUsdExact(row.value)}</td>
                  <td className="num figures">
                    {row.weightNowBps === null ? "—" : formatBps(row.weightNowBps)}
                  </td>
                  <td className="num figures">
                    {row.weightNextBps === null ? "—" : formatBps(row.weightNextBps)}
                  </td>
                  <td className="num figures">{formatUsdExact(row.credit)}</td>
                  <td className="num figures">
                    {row.hedged === null
                      ? "—"
                      : row.hedged === 0n
                        ? "not hedged"
                        : formatUsdExact(row.hedged)}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}
