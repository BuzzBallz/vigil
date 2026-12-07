import type { CSSProperties, ReactNode } from "react";

import { formatBps, formatUsd, formatUsdShort } from "../../lib/format.ts";
import type { Card } from "./cards.ts";
import { Roll } from "./roll.tsx";

/** Three amounts side by side. A lower credit shows as a gauge that empties from today's level. */
export function Cards({
  cards,
  unit,
  notes,
}: {
  readonly cards: readonly Card[];
  /** What the percentage is a share of. */
  readonly unit: string;
  readonly notes: readonly (string | null)[];
}): ReactNode {
  const present = cards[0]?.level ?? 0;
  return (
    <ul className="cards">
      {cards.map((card, index) => {
        const lower = card.amount !== null && card.level < present;
        const percent = formatBps(Math.round(card.level * 10_000));
        return (
          <li key={card.label} className="card" data-current={index === 0 || undefined}>
            <h2>{card.label}</h2>
            {card.amount === null ? (
              <p className="card-absent">not available</p>
            ) : card.amount < 0n ? (
              <>
                <p className="card-absent">No new borrowing</p>
                <p className="card-small figures">{formatUsd(card.amount)}</p>
              </>
            ) : (
              <>
                <p className="card-lead">Borrow up to</p>
                <p className="card-amount figures" title={formatUsd(card.amount)}>
                  <span aria-hidden="true">
                    <Roll text={formatUsdShort(card.amount)} />
                  </span>
                  <span className="sr-only">{formatUsd(card.amount)}</span>
                </p>
              </>
            )}
            <div
              className="gauge"
              aria-hidden="true"
              style={{ "--level": card.level, "--from": present } as CSSProperties}
            >
              {lower && <span className="gauge-lost" />}
              <span className="gauge-fill" />
            </div>
            <p className="card-small">
              {card.amount !== null && (
                <>
                  <span className="figures">{percent}</span> {unit}
                  {lower && <strong> · lower</strong>}
                </>
              )}
              {notes[index] != null && <span className="card-note">{notes[index]}</span>}
            </p>
          </li>
        );
      })}
    </ul>
  );
}
