"use client";

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { getWallets } from "@wallet-standard/app";
import type { Wallet } from "@wallet-standard/base";
import { StandardConnect } from "@wallet-standard/features";
import { createContext, useContext, useState, useSyncExternalStore } from "react";
import type { ReactNode } from "react";

import { shortAddress } from "../lib/format.ts";

const registry = typeof window === "undefined" ? undefined : getWallets();
const noWallets: readonly Wallet[] = [];

function subscribe(onChange: () => void): () => void {
  return registry?.on("register", onChange) ?? (() => undefined);
}

/** Wallet Standard wallets that connect and speak Solana. */
function useWallets(): readonly Wallet[] {
  const all = useSyncExternalStore(
    subscribe,
    () => registry?.get() ?? noWallets,
    () => noWallets,
  );
  return all.filter(
    (wallet) =>
      StandardConnect in wallet.features &&
      wallet.chains.some((chain) => chain.startsWith("solana:")),
  );
}

const WalletContext = createContext<Address | null>(null);
const ConnectContext = createContext<(wallet: Wallet) => Promise<void>>(() => Promise.resolve());

export function WalletProvider({ children }: { readonly children: ReactNode }): ReactNode {
  const [owner, setOwner] = useState<Address | null>(null);
  const connect = async (wallet: Wallet): Promise<void> => {
    const feature = wallet.features[StandardConnect] as
      { connect: () => Promise<{ accounts: readonly { address: string }[] }> } | undefined;
    const first = (await feature?.connect())?.accounts[0];
    if (first !== undefined) {
      setOwner(address(first.address));
    }
  };
  return (
    <ConnectContext value={connect}>
      <WalletContext value={owner}>{children}</WalletContext>
    </ConnectContext>
  );
}

/** The connected wallet's address, or null. */
export const useOwner = (): Address | null => useContext(WalletContext);

export function WalletButton(): ReactNode {
  const wallets = useWallets();
  const owner = useOwner();
  const connect = useContext(ConnectContext);
  if (owner !== null) {
    return <span className="chip">{shortAddress(owner)}</span>;
  }
  if (wallets.length === 0) {
    return <span className="muted">No Solana wallet found</span>;
  }
  return (
    <span className="row">
      {wallets.map((wallet) => (
        <button key={wallet.name} type="button" onClick={() => void connect(wallet)}>
          {wallet.name}
        </button>
      ))}
    </span>
  );
}
