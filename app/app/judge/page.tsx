import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import type { ReactNode } from "react";

import { Simulator } from "../../components/judge/simulator.tsx";
import riskParams from "../../../risk/out/risk-params.json";
import { fetchBuyingPower, fetchMarginAccount, fetchPool } from "../../lib/chain.ts";
import { formatUsdc, shortAddress } from "../../lib/format.ts";

export const dynamic = "force-dynamic";

function parseOwner(raw: string | string[] | undefined): Address | null {
  if (typeof raw !== "string" || raw === "") {
    return null;
  }
  try {
    return address(raw);
  } catch {
    return null;
  }
}

async function Account({ owner }: { readonly owner: Address }): Promise<ReactNode> {
  try {
    const { account, address: marginAddress } = await fetchMarginAccount(owner);
    if (account === null) {
      return <p className="muted">No margin account at {shortAddress(marginAddress)}.</p>;
    }
    const power = await fetchBuyingPower(owner);
    return (
      <>
        <dl>
          <dt>Margin account</dt>
          <dd>{shortAddress(marginAddress)}</dd>
          <dt>Phoenix linked</dt>
          <dd>{account.linked ? "yes" : "no"}</dd>
          <dt>Recovery state</dt>
          <dd>{account.recovery}</dd>
          <dt>Debt shares</dt>
          <dd>{account.debtShares.toString()}</dd>
          <dt>Positions</dt>
          <dd>
            {account.positions.length === 0
              ? "none"
              : account.positions
                  .map((p) => `${shortAddress(p.mint)}: ${p.amount.toString()}`)
                  .join(", ")}
          </dd>
          {power !== null && (
            <>
              <dt>Session now</dt>
              <dd>{power.sessionNow ?? "calendar does not cover now"}</dd>
              <dt>Buying power now / tonight / weekend</dt>
              <dd>
                {formatUsdc(power.now)} / {formatUsdc(power.tonight)} / {formatUsdc(power.weekend)}{" "}
                USD
              </dd>
              <dt>Active flags</dt>
              <dd>{power.flags.length === 0 ? "none" : power.flags.join(", ")}</dd>
            </>
          )}
        </dl>
      </>
    );
  } catch (error: unknown) {
    return <p className="error">{String(error)}</p>;
  }
}

export default async function Judge({
  searchParams,
}: {
  readonly searchParams: Promise<Record<string, string | string[] | undefined>>;
}): Promise<ReactNode> {
  const owner = parseOwner((await searchParams)["owner"]);
  const { account: pool, address: poolAddress } = await fetchPool();
  const simulated = riskParams.hashed.assets.flatMap((asset) =>
    asset.weight_table === undefined
      ? []
      : [{ perp: asset.perp, mint: asset.mint, table: asset.weight_table }],
  );

  return (
    <>
      <p className="muted">
        Read-only view of the real accounts. Nothing here signs a transaction.
      </p>
      <section>
        <h2>Pool</h2>
        {pool === null ? (
          <p className="muted">
            No pool at {shortAddress(poolAddress)}: the program is not deployed here yet.
          </p>
        ) : (
          <dl>
            <dt>Pool account</dt>
            <dd>{shortAddress(poolAddress)}</dd>
            <dt>USDC cash</dt>
            <dd>{formatUsdc(pool.ledger.cash)}</dd>
            <dt>Lender shares</dt>
            <dd>{pool.ledger.totalShares.toString()}</dd>
            <dt>Debt shares</dt>
            <dd>{pool.ledger.totalDebtShares.toString()}</dd>
            <dt>Deposits / borrowing</dt>
            <dd>
              {pool.depositsPaused ? "paused" : "open"} / {pool.borrowingPaused ? "paused" : "open"}
            </dd>
          </dl>
        )}
      </section>
      <section>
        <h2>Look up an account</h2>
        <form method="get">
          <input name="owner" placeholder="Owner address" defaultValue={owner ?? ""} size={48} />{" "}
          <button type="submit">Look up</button>
        </form>
        {owner !== null && <Account owner={owner} />}
      </section>
      <section>
        <h2>Portfolio simulator</h2>
        <Simulator assets={simulated} />
      </section>
    </>
  );
}
