import { PROGRAM_ID } from "@vigil/client";
import type { ReactNode } from "react";

/** The program's address in full, linked to the explorer, and where the launch's other addresses are. */
export function ProgramLine(): ReactNode {
  return (
    <p className="muted address-line">
      Program on Solana mainnet:{" "}
      <a className="figures" href={`https://solscan.io/account/${PROGRAM_ID}`}>
        {PROGRAM_ID}
      </a>
      . The pool, its vault, the calendar and the launch's accounts are in the{" "}
      <a href="https://github.com/BuzzBallz/vigil#what-happened-on-mainnet">
        repository's address table
      </a>
      .
    </p>
  );
}
