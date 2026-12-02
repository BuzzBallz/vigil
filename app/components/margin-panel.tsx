"use client";

import type { ReactNode } from "react";

import { fetchMarginAccount } from "../lib/chain.ts";
import { shortAddress } from "../lib/format.ts";
import { useOwnerRead } from "./use-owner-read.ts";

export function MarginPanel(): ReactNode {
  const read = useOwnerRead(fetchMarginAccount);
  if (read.status === "no-wallet") {
    return <p className="muted">Connect a wallet to read your margin account.</p>;
  }
  if (read.status === "loading") {
    return <p className="muted">Reading your margin account…</p>;
  }
  if (read.status === "error") {
    return <p className="error">{read.message}</p>;
  }
  const { account, address } = read.value;
  if (account === null) {
    return <p className="muted">No margin account yet at {shortAddress(address)}.</p>;
  }
  return (
    <dl>
      <dt>Margin account</dt>
      <dd>{shortAddress(address)}</dd>
      <dt>Phoenix linked</dt>
      <dd>{account.linked ? "yes" : "no"}</dd>
      <dt>Collateral positions</dt>
      <dd>{account.positions.length}</dd>
      <dt>Debt shares</dt>
      <dd>{account.debtShares.toString()}</dd>
    </dl>
  );
}
