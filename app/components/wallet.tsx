"use client";

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { getWallets } from "@wallet-standard/app";
import type { Wallet, WalletAccount } from "@wallet-standard/base";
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

interface Connection {
  readonly wallet: Wallet;
  readonly account: WalletAccount;
}

const WalletContext = createContext<Connection | null>(null);
const ConnectContext = createContext<(wallet: Wallet) => Promise<void>>(() => Promise.resolve());

export function WalletProvider({ children }: { readonly children: ReactNode }): ReactNode {
  const [connection, setConnection] = useState<Connection | null>(null);
  const connect = async (wallet: Wallet): Promise<void> => {
    const feature = wallet.features[StandardConnect] as
      { connect: () => Promise<{ accounts: readonly WalletAccount[] }> } | undefined;
    const first = (await feature?.connect())?.accounts[0];
    if (first !== undefined) {
      setConnection({ wallet, account: first });
    }
  };
  return (
    <ConnectContext value={connect}>
      <WalletContext value={connection}>{children}</WalletContext>
    </ConnectContext>
  );
}

/** The connected wallet and account, or null. */
export const useConnection = (): Connection | null => useContext(WalletContext);

/** The connected wallet's address, or null. */
export function useOwner(): Address | null {
  const account = useConnection()?.account;
  return account === undefined ? null : address(account.address);
}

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
