"use client";

import { limitTicks, microUsdPerShare, parseTokenAmount } from "@vigil/client";
import type { PerpMarket } from "@vigil/client";
import { useState } from "react";
import type { ReactNode } from "react";

import { MIXED_SEPARATORS, amountProblem, decimalText, readAmount } from "../../lib/amount.ts";
import { TOLERANCE_BPS } from "../../lib/borrow-actions.ts";
import type { CashAction, OrderRequest } from "../../lib/borrow-actions.ts";
import type { TicketReasons } from "../../lib/desk-gates.ts";
import { formatPercentSigned, formatTokens, formatUsd, formatUsdExact } from "../../lib/format.ts";
import { formatLots } from "../../lib/phoenix-trader.ts";
import { Amount, Reason, Row, Segments, plainAmount } from "./fields.tsx";

export interface TicketCollateral {
  readonly mint: string;
  readonly token: string;
  /** Decimals of the amount typed: the token's own, or six where the demo holds a USD value. */
  readonly decimals: number;
  /** What the amount is counted in, after the field. */
  readonly unit: string;
  /** In the wallet, in that unit. Null: not known, or no token account. */
  readonly wallet: bigint | null;
  /** In escrow, in that unit. Null: not read, no wallet is connected. */
  readonly held: bigint | null;
}

export interface TicketMarket {
  readonly index: number;
  readonly token: string;
  /** Undefined: not read yet. Null: the slot is not a live perp. */
  readonly market: PerpMarket | null | undefined;
  /** The trading account's position on it, in base lots: negative is short. */
  readonly baseLots: bigint;
}

export interface SetupStep {
  readonly label: string;
  readonly done: boolean;
  /** What the step shows instead of a button: its state, in words. */
  readonly value: string;
  readonly action: {
    readonly label: string;
    /** Why the button cannot run. Null: it can. */
    readonly reason: string | null;
    readonly run: () => void;
  } | null;
}

export interface TicketFigures {
  readonly walletUsdc: bigint | null;
  readonly tradingCash: bigint | null;
  readonly debt: bigint | null;
  /** What can still be borrowed now. */
  readonly available: bigint | null;
}

/** Each resolves true once the step went through: the form is cleared then, and only then. */
export interface TicketActions {
  readonly deposit: (mint: string, amount: string) => Promise<boolean>;
  readonly cash: (action: CashAction, amount: string) => Promise<boolean>;
  readonly order: (index: number, order: OrderRequest) => Promise<boolean>;
  readonly sell: (mint: string, amount: string) => Promise<boolean>;
}

const TABS = ["Deposit", "Cash", "Trade", "Sell to repay"] as const;
type Tab = (typeof TABS)[number];
type CashKind = "borrow" | "repay" | "withdraw";

const usd = (value: bigint | null): string => (value === null ? "—" : formatUsdExact(value));

/**
 * The order and cash ticket: one tab per step of a borrower's flow. What a submit sends is built
 * by the caller; the ticket only reads the amounts and says why a step is off.
 */
export function Ticket({
  blocked,
  busy,
  setup,
  collaterals,
  markets,
  marketIndex,
  onMarket,
  figures,
  reasons,
  actions,
  demo,
}: {
  /** Why nothing can be sent at all (no wallet, no pool). Null: the tabs decide. */
  readonly blocked: string | null;
  /** A step is on its way: one at a time. */
  readonly busy: boolean;
  /** The account's setup, shown until it is open and linked. Empty: ready. */
  readonly setup: readonly SetupStep[];
  readonly collaterals: readonly TicketCollateral[];
  readonly markets: readonly TicketMarket[];
  readonly marketIndex: number | null;
  readonly onMarket: (index: number) => void;
  readonly figures: TicketFigures;
  readonly reasons: TicketReasons;
  readonly actions: TicketActions;
  readonly demo: boolean;
}): ReactNode {
  const [tab, setTab] = useState<Tab>("Deposit");
  const [mint, setMint] = useState("");
  const [deposit, setDeposit] = useState("");
  const [cashKind, setCashKind] = useState<CashKind>("borrow");
  const [repayFrom, setRepayFrom] = useState<"wallet" | "trade">("wallet");
  const [cash, setCash] = useState("");
  const [side, setSide] = useState<"buy" | "sell">("buy");
  const [size, setSize] = useState("");
  const [reduceOnly, setReduceOnly] = useState(false);
  const [sellMint, setSellMint] = useState("");
  const [sell, setSell] = useState("");

  const waiting = busy ? "A step is on its way: one at a time." : null;
  const first = (...candidates: (string | null)[]): string | null =>
    candidates.find((candidate) => candidate !== null) ?? null;

  // Deposit
  const collateral = collaterals.find((candidate) => candidate.mint === mint) ?? collaterals[0];
  const depositRaw = collateral === undefined ? null : readAmount(deposit, collateral.decimals);
  const depositReason = first(
    blocked,
    reasons.deposit,
    collateral === undefined ? "No collateral asset is listed on chain." : null,
    collateral === undefined ? null : amountProblem(deposit, collateral.unit, collateral.decimals),
    collateral !== undefined && collateral.wallet !== null && (depositRaw ?? 0n) > collateral.wallet
      ? `Your wallet holds ${formatTokens(collateral.wallet, collateral.decimals)} ${collateral.unit}.`
      : null,
    waiting,
  );

  // Cash
  const cashAction: CashAction =
    cashKind === "borrow"
      ? "borrow"
      : cashKind === "withdraw"
        ? "withdraw"
        : repayFrom === "wallet"
          ? "repayWallet"
          : "repayTrade";
  const cashRaw = readAmount(cash, 6);
  const over = (limit: bigint | null, text: (limit: bigint) => string): string | null =>
    limit !== null && cashRaw !== null && cashRaw > limit ? text(limit) : null;
  const cashReason = first(
    blocked,
    reasons[cashAction],
    amountProblem(cash, "USDC", 6),
    cashAction === "borrow"
      ? over(figures.available, (limit) => `${formatUsdExact(limit)} is left to borrow now.`)
      : null,
    cashAction === "repayWallet"
      ? over(figures.walletUsdc, (limit) => `Your wallet holds ${formatUsdExact(limit)}.`)
      : null,
    cashAction === "repayTrade" || cashAction === "withdraw"
      ? over(figures.tradingCash, (limit) => `The trading account holds ${formatUsdExact(limit)}.`)
      : null,
    waiting,
  );
  const cashMax =
    cashAction === "borrow"
      ? figures.available
      : cashAction === "repayWallet"
        ? figures.debt !== null && figures.walletUsdc !== null
          ? figures.debt < figures.walletUsdc
            ? figures.debt
            : figures.walletUsdc
          : null
        : cashAction === "repayTrade"
          ? figures.debt !== null && figures.tradingCash !== null
            ? figures.debt < figures.tradingCash
              ? figures.debt
              : figures.tradingCash
            : null
          : figures.tradingCash;
  const CASH_SUBMIT: Readonly<Record<CashAction, string>> = {
    borrow: "Borrow into the trading account",
    repayWallet: "Repay from the wallet",
    repayTrade: "Repay from the trading account",
    withdraw: "Withdraw to the wallet",
  };

  // Trade
  const chosen = markets.find((candidate) => candidate.index === marketIndex) ?? markets[0];
  const market = chosen?.market ?? null;
  const sizePlain = decimalText(size);
  const lots =
    market === null || sizePlain === null
      ? null
      : parseTokenAmount(sizePlain, market.baseLotDecimals);
  const limit = market === null ? null : limitTicks(market.markTicks, side, TOLERANCE_BPS);
  const held = chosen?.baseLots ?? 0n;
  const reduces = held !== 0n && held > 0n !== (side === "buy");
  const tradeReason = first(
    blocked,
    reasons.trade,
    chosen === undefined ? "No listed collateral has a Phoenix market." : null,
    chosen?.market === null ? "This market could not be read on Phoenix." : null,
    sizePlain === null ? MIXED_SEPARATORS : null,
    size !== "" && lots === null && market !== null
      ? `The size has at most ${String(market.baseLotDecimals)} decimals.`
      : null,
    reduceOnly && !reduces
      ? `Reduce only: there is no ${side === "buy" ? "short" : "long"} position to reduce.`
      : null,
    waiting,
  );

  // Sell to repay
  const sellable = collaterals.filter((candidate) => (candidate.held ?? 0n) > 0n);
  const selling = sellable.find((candidate) => candidate.mint === sellMint) ?? sellable[0];
  const sellRaw = selling === undefined ? null : readAmount(sell, selling.decimals);
  const sellReason = first(
    blocked,
    reasons.sell,
    selling === undefined ? "No collateral is deposited." : null,
    selling === undefined ? null : amountProblem(sell, selling.unit, selling.decimals),
    selling?.held != null && (sellRaw ?? 0n) > selling.held
      ? `${formatTokens(selling.held, selling.decimals)} ${selling.unit} is deposited.`
      : null,
    waiting,
  );

  const off = (reason: string | null, raw: bigint | null): boolean =>
    reason !== null || raw === null || raw === 0n;

  return (
    <>
      <h2 className="t-title">Order and cash ticket</h2>
      {setup.length > 0 && (
        <ol className="desk-setup" aria-label="Account setup">
          {setup.map((step) => (
            <li key={step.label} data-done={step.done || undefined}>
              <span className="desk-setup-label">{step.label}</span>
              {step.action === null ? (
                <span className="desk-setup-value">{step.value}</span>
              ) : (
                <button
                  type="button"
                  disabled={busy || blocked !== null || step.action.reason !== null}
                  onClick={step.action.run}
                >
                  {step.action.label}
                </button>
              )}
              {step.action?.reason != null && (
                <span className="desk-setup-why">{step.action.reason}</span>
              )}
            </li>
          ))}
        </ol>
      )}
      <div className="tabs desk-tabs">
        <div role="tablist" aria-label="Step">
          {TABS.map((name, index) => (
            <button
              key={name}
              id={`ticket-tab-${String(index)}`}
              type="button"
              role="tab"
              aria-selected={tab === name}
              aria-controls="ticket-panel"
              tabIndex={tab === name ? 0 : -1}
              onClick={() => {
                setTab(name);
              }}
              onKeyDown={(event) => {
                const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
                if (step === 0) return;
                const target = (index + step + TABS.length) % TABS.length;
                const next = TABS[target];
                if (next === undefined) return;
                setTab(next);
                document.getElementById(`ticket-tab-${String(target)}`)?.focus();
              }}
            >
              {name}
            </button>
          ))}
        </div>
        <div
          id="ticket-panel"
          role="tabpanel"
          aria-labelledby={`ticket-tab-${String(TABS.indexOf(tab))}`}
          className="desk-form"
        >
          {tab === "Deposit" && (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (collateral === undefined || off(depositReason, depositRaw)) return;
                void actions
                  .deposit(collateral.mint, decimalText(deposit) ?? deposit)
                  .then((done) => {
                    if (done) setDeposit("");
                  });
              }}
            >
              <p className="desk-lead">
                Put a stock token in the program&apos;s escrow. It becomes your borrow limit, at the
                weight of the session.
              </p>
              {collaterals.length > 1 && (
                <label className="desk-pick">
                  <span className="desk-amount-label">Token</span>
                  <select
                    value={collateral?.mint ?? ""}
                    onChange={(event) => {
                      setMint(event.target.value);
                    }}
                  >
                    {collaterals.map((candidate) => (
                      <option key={candidate.mint} value={candidate.mint}>
                        {candidate.token}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <Amount
                label="Amount"
                unit={collateral?.unit ?? ""}
                value={deposit}
                onChange={setDeposit}
                disabled={blocked !== null}
                onMax={
                  collateral?.wallet == null
                    ? undefined
                    : () => {
                        setDeposit(plainAmount(collateral.wallet ?? 0n, collateral.decimals));
                      }
                }
              />
              <dl className="rows">
                <Row
                  label="In your wallet"
                  value={
                    collateral?.wallet == null
                      ? "—"
                      : `${formatTokens(collateral.wallet, collateral.decimals)} ${collateral.unit}`
                  }
                />
                <Row
                  label="In escrow"
                  value={
                    collateral?.held == null
                      ? "—"
                      : `${formatTokens(collateral.held, collateral.decimals)} ${collateral.unit}`
                  }
                />
              </dl>
              <button
                type="submit"
                className="desk-submit"
                disabled={off(depositReason, depositRaw)}
              >
                Deposit {collateral?.token ?? "collateral"}
              </button>
              <Reason text={depositReason} />
            </form>
          )}

          {tab === "Cash" && (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (off(cashReason, cashRaw)) return;
                void actions.cash(cashAction, decimalText(cash) ?? cash).then((done) => {
                  if (done) setCash("");
                });
              }}
            >
              <Segments
                label="Cash step"
                value={cashKind}
                onChange={setCashKind}
                options={[
                  ["borrow", "Borrow"],
                  ["repay", "Repay"],
                  ["withdraw", "Withdraw"],
                ]}
              />
              <p className="desk-lead">
                {cashKind === "borrow"
                  ? "USDC from the pool lands in your Phoenix trading account, as margin for the perp."
                  : cashKind === "repay"
                    ? "Pay the debt down, from the wallet or straight from the trading account."
                    : "Move USDC out of the trading account to your wallet. The debt stays."}
              </p>
              {cashKind === "repay" && (
                <Segments
                  label="Repay from"
                  value={repayFrom}
                  onChange={setRepayFrom}
                  options={[
                    ["wallet", "From the wallet"],
                    ["trade", "From the trading account"],
                  ]}
                />
              )}
              <Amount
                label="Amount"
                unit="USDC"
                value={cash}
                onChange={setCash}
                disabled={blocked !== null}
                onMax={
                  cashMax === null
                    ? undefined
                    : () => {
                        setCash(plainAmount(cashMax, 6));
                      }
                }
              />
              <dl className="rows">
                {cashKind === "borrow" && (
                  <Row label="Left to borrow now" value={usd(figures.available)} />
                )}
                <Row label="Debt" value={usd(figures.debt)} />
                {cashAction === "repayWallet" ? (
                  <Row label="USDC in your wallet" value={usd(figures.walletUsdc)} />
                ) : (
                  <Row label="Trading cash" value={usd(figures.tradingCash)} />
                )}
              </dl>
              <button type="submit" className="desk-submit" disabled={off(cashReason, cashRaw)}>
                {CASH_SUBMIT[cashAction]}
              </button>
              <Reason text={cashReason} />
            </form>
          )}

          {tab === "Trade" && (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (chosen === undefined || sizePlain === null || off(tradeReason, lots)) return;
                void actions
                  .order(chosen.index, { side, size: sizePlain, reduceOnly })
                  .then((done) => {
                    if (done) setSize("");
                  });
              }}
            >
              <Segments
                label="Side"
                value={side}
                onChange={setSide}
                options={[
                  ["buy", "Buy / long"],
                  ["sell", "Sell / short"],
                ]}
              />
              {markets.length > 1 && (
                <label className="desk-pick">
                  <span className="desk-amount-label">Market</span>
                  <select
                    value={chosen?.index ?? ""}
                    onChange={(event) => {
                      onMarket(Number(event.target.value));
                    }}
                  >
                    {markets.map((candidate) => (
                      <option key={candidate.index} value={candidate.index}>
                        {candidate.market?.symbol ?? candidate.token.replace(/x$/, "")}-PERP
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <Amount
                label="Size"
                unit={market === null ? "shares" : market.symbol}
                value={size}
                onChange={setSize}
                disabled={blocked !== null}
                onMax={
                  reduces && market !== null
                    ? () => {
                        setSize(formatLots(held < 0n ? -held : held, market.baseLotDecimals));
                      }
                    : undefined
                }
              />
              <label className="desk-check">
                <input
                  type="checkbox"
                  checked={reduceOnly}
                  disabled={blocked !== null}
                  onChange={(event) => {
                    setReduceOnly(event.target.checked);
                  }}
                />
                <span>Reduce only</span>
              </label>
              <dl className="rows">
                <Row
                  label="Mark"
                  value={
                    market === null ? "—" : formatUsd(microUsdPerShare(market, market.markTicks))
                  }
                />
                <Row
                  label={`Limit the order carries`}
                  value={
                    market === null || limit === null ? (
                      "—"
                    ) : (
                      <>
                        {formatUsd(microUsdPerShare(market, limit))}{" "}
                        <span className="muted">
                          {formatPercentSigned(
                            Number(((limit - market.markTicks) * 1_000_000n) / market.markTicks) /
                              100,
                          )}
                        </span>
                      </>
                    )
                  }
                />
                <Row
                  label="Notional at the mark"
                  value={
                    market === null || lots === null
                      ? "—"
                      : formatUsdExact(lots * market.markTicks * market.tickSize)
                  }
                />
                <Row
                  label="Your position"
                  value={
                    market === null || held === 0n
                      ? "none"
                      : `${held > 0n ? "long" : "short"} ${formatLots(held < 0n ? -held : held, market.baseLotDecimals)}`
                  }
                />
              </dl>
              <p className="desk-fine">
                Immediate or cancel, at most {TOLERANCE_BPS / 100}% from the mark read when you
                submit.{" "}
                {demo
                  ? "The demo fills at that mark: it has no order book."
                  : "Your wallet trades the account directly; Vigil does not sit in the path."}
              </p>
              <button
                type="submit"
                className="desk-submit"
                data-side={side}
                disabled={off(tradeReason, lots)}
              >
                {side === "buy" ? "Buy" : "Sell"} {size === "" ? "" : `${size} `}
                {market?.symbol ?? "perp"}
                {reduceOnly ? ", reduce only" : ""}
              </button>
              <Reason text={tradeReason} />
            </form>
          )}

          {tab === "Sell to repay" && (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (selling === undefined || off(sellReason, sellRaw)) return;
                void actions.sell(selling.mint, decimalText(sell) ?? sell).then((done) => {
                  if (done) setSell("");
                });
              }}
            >
              <p className="desk-lead">
                One transaction: release the shares, swap them on Jupiter, repay, check health. If
                any step fails, nothing happens.
              </p>
              {sellable.length > 1 && (
                <label className="desk-pick">
                  <span className="desk-amount-label">Collateral</span>
                  <select
                    value={selling?.mint ?? ""}
                    onChange={(event) => {
                      setSellMint(event.target.value);
                    }}
                  >
                    {sellable.map((candidate) => (
                      <option key={candidate.mint} value={candidate.mint}>
                        {candidate.token}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <Amount
                label="Amount to sell"
                unit={selling?.unit ?? collaterals[0]?.unit ?? ""}
                value={sell}
                onChange={setSell}
                disabled={blocked !== null || reasons.sell !== null}
                onMax={
                  selling === undefined
                    ? undefined
                    : () => {
                        setSell(plainAmount(selling.held ?? 0n, selling.decimals));
                      }
                }
              />
              <dl className="rows">
                <Row
                  label="In escrow"
                  value={
                    selling?.held == null
                      ? "—"
                      : `${formatTokens(selling.held, selling.decimals)} ${selling.unit}`
                  }
                />
                <Row label="Debt" value={usd(figures.debt)} />
              </dl>
              <button type="submit" className="desk-submit" disabled={off(sellReason, sellRaw)}>
                Sell and repay
              </button>
              <Reason text={sellReason} />
            </form>
          )}
        </div>
      </div>
    </>
  );
}
