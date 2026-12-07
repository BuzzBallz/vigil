import { COLLATERAL_FLAGS } from "@vigil/client";
import type { Session } from "@vigil/client";
import type { ReactNode } from "react";

import type { AccountClock } from "../../lib/chain.ts";
import { formatUsd } from "../../lib/format.ts";
import { tonightPower } from "./cards.ts";

export interface Figure {
  readonly label: string;
  readonly value: string;
  readonly note: string;
}

export function accountFigures(account: AccountClock, night: Session | null): Figure[] {
  const tonight = tonightPower(account, night);
  return [
    {
      label: "Buying power now",
      value: formatUsd(account.NOW.buyingPower),
      note: "valued by the program, as of now",
    },
    {
      label: "Tonight",
      value: tonight === null ? "not available" : formatUsd(tonight),
      note: night === null ? "not covered" : `the lower of extended and ${night.toLowerCase()}`,
    },
    {
      label: "This weekend",
      value: formatUsd(account.WEEKEND.buyingPower),
      note: "weekend weights",
    },
  ];
}

export function Figures({ figures }: { readonly figures: readonly Figure[] }): ReactNode {
  return (
    <dl className="power">
      {figures.map((figure) => (
        <div key={figure.label}>
          <dt>{figure.label}</dt>
          <dd className={figure.value === "not available" ? "absent" : undefined}>
            {figure.value}
          </dd>
          <dd className="muted">{figure.note}</dd>
        </div>
      ))}
    </dl>
  );
}

export function Freeze({ flags }: { readonly flags: number }): ReactNode {
  if ((flags & COLLATERAL_FLAGS.BORROWING_FROZEN) === 0) return null;
  return (
    <p className="error">
      {(flags & COLLATERAL_FLAGS.TWO_CLOCK_DISAGREEMENT) !== 0
        ? "The calendar and Phoenix disagree on the session: the lower weights apply. "
        : ""}
      Borrowing is frozen for this account right now.
    </p>
  );
}
