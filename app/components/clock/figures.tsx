import { COLLATERAL_FLAGS } from "@vigil/client";
import type { Session } from "@vigil/client";
import type { ReactNode } from "react";

import type { AccountClock } from "../../lib/chain.ts";
import { formatUsd } from "../../lib/format.ts";

export interface Figure {
  readonly label: string;
  readonly value: string;
  readonly note: string;
}

export function accountFigures(account: AccountClock, night: Session | null): Figure[] {
  const evening = account.EXTENDED.buyingPower;
  const later = night === null ? null : account[night].buyingPower;
  return [
    {
      label: "Buying power now",
      value: formatUsd(account.NOW.buyingPower),
      note: "view_health, as of now",
    },
    {
      label: "Tonight",
      value: later === null ? "not available" : formatUsd(later < evening ? later : evening),
      note: night === null ? "not covered" : `the lower of EXTENDED and ${night}`,
    },
    { label: "This weekend", value: formatUsd(account.WEEKEND.buyingPower), note: "WEEKEND" },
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
        ? "The two clocks disagree (calendar and Phoenix price regime): the more conservative weights apply. "
        : ""}
      Borrowing is frozen for this account right now.
    </p>
  );
}
