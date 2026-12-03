"use client";

import type { ReactNode } from "react";

import { applyDemo, DEMO_BORROW_RATE_BPS, DEMO_CAP, startingBook } from "../../lib/demo.ts";
import { formatBps, formatUsd } from "../../lib/format.ts";
import { Figures } from "../clock/figures.tsx";
import { AmountForm } from "./amount-form.tsx";
import { useDemoBook } from "./demo-book.tsx";

export function DemoLend({ firstMint }: { readonly firstMint: string }): ReactNode {
  const [book, setBook] = useDemoBook(startingBook(firstMint));
  const total = book.cash + book.poolDebt;
  return (
    <div className="play play-page">
      <p className="chip">Demo pool, fictional: nothing is signed or sent</p>
      <Figures
        figures={[
          {
            label: "Utilisation",
            value: formatBps(Number((book.poolDebt * 10_000n) / total)),
            note: "debt over cash plus debt",
          },
          {
            label: "Borrow rate",
            value: formatBps(DEMO_BORROW_RATE_BPS),
            note: "fixed in the demo",
          },
          {
            label: "Room under the cap",
            value: formatUsd(DEMO_CAP - total),
            note: "can still be deposited",
          },
          { label: "USDC in the pool", value: formatUsd(book.cash), note: "to redeem or borrow" },
        ]}
      />
      <h2>Your position</h2>
      <p>
        Lent <strong className="figures">{formatUsd(book.lent)}</strong>, in the wallet{" "}
        <strong className="figures">{formatUsd(book.wallet)}</strong>.
      </p>
      <AmountForm
        label="USDC amount"
        actions={[
          { id: "lend", name: "Deposit" },
          { id: "redeem", name: "Redeem" },
        ]}
        onAct={(id, amount) => {
          const result = applyDemo(book, { kind: id as "lend" | "redeem", amount }, [], null);
          if (result.ok) setBook(result.book);
          return result;
        }}
      />
    </div>
  );
}
