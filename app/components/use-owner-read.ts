"use client";

import type { Address } from "@solana/kit";
import { useEffect, useState } from "react";

import { useOwner } from "./wallet.tsx";

export type Read<T> =
  | { readonly status: "no-wallet" }
  | { readonly status: "loading" }
  | { readonly status: "error"; readonly message: string }
  | { readonly status: "done"; readonly value: T };

/** Runs `read` for the connected wallet's address, again when the wallet changes. */
export function useOwnerRead<T>(read: (owner: Address) => Promise<T>): Read<T> {
  const owner = useOwner();
  const [state, setState] = useState<Read<T>>({ status: "loading" });

  useEffect(() => {
    if (owner === null) {
      return;
    }
    let current = true;
    setState({ status: "loading" });
    read(owner)
      .then((value) => {
        if (current) setState({ status: "done", value });
      })
      .catch((error: unknown) => {
        if (current) setState({ status: "error", message: String(error) });
      });
    return () => {
      current = false;
    };
  }, [owner, read]);

  return owner === null ? { status: "no-wallet" } : state;
}
