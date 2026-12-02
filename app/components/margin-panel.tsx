"use client";

import type { MarginAccount } from "@vigil/client";
import { useEffect, useState } from "react";
import type { ReactNode } from "react";

import { fetchMarginAccount } from "../lib/chain.ts";
import type { Fetched } from "../lib/chain.ts";
import { shortAddress } from "../lib/format.ts";
import { useOwner } from "./wallet.tsx";

type State =
  | { readonly status: "loading" }
  | { readonly status: "error"; readonly message: string }
  | { readonly status: "done"; readonly result: Fetched<MarginAccount> };

export function MarginPanel(): ReactNode {
  const owner = useOwner();
  const [state, setState] = useState<State>({ status: "loading" });

  useEffect(() => {
    if (owner === null) {
      return;
    }
    let current = true;
    fetchMarginAccount(owner)
      .then((result) => {
        if (current) setState({ status: "done", result });
      })
      .catch((error: unknown) => {
        if (current) setState({ status: "error", message: String(error) });
      });
    return () => {
      current = false;
    };
  }, [owner]);

  if (owner === null) {
    return <p className="muted">Connect a wallet to read your margin account.</p>;
  }
  if (state.status === "loading") {
    return <p className="muted">Reading your margin account…</p>;
  }
  if (state.status === "error") {
    return <p className="error">{state.message}</p>;
  }
  const { account, address } = state.result;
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
