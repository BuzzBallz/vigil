import type { ReactNode } from "react";

import type { Receipt } from "../../lib/receipts.ts";
import { repoFile } from "../../lib/repo.ts";

const SHOWN = 3;

function Claims({
  heading,
  items,
  none,
}: {
  readonly heading: string;
  readonly items: readonly string[];
  readonly none: string;
}): ReactNode {
  const list = (part: readonly string[]): ReactNode => (
    <ul>
      {part.map((item) => (
        <li key={item}>{item}</li>
      ))}
    </ul>
  );
  return (
    <div>
      <h4>
        {heading} {items.length > 0 && <span className="figures">{items.length}</span>}
      </h4>
      {items.length === 0 ? <p className="muted">{none}</p> : list(items.slice(0, SHOWN))}
      {items.length > SHOWN && (
        <details>
          <summary>{items.length - SHOWN} more</summary>
          {list(items.slice(SHOWN))}
        </details>
      )}
    </div>
  );
}

/** Each receipt with what it proves and what it does not, side by side. */
export function ReceiptList({ receipts }: { readonly receipts: readonly Receipt[] }): ReactNode {
  return receipts.map((receipt) => (
    <article key={receipt.file} className="receipt">
      <h3>{receipt.title}</h3>
      <p>
        <a href={repoFile(receipt.file)}>{receipt.file}</a>
      </p>
      <div className="claims">
        <Claims
          heading="Proven"
          items={receipt.proven}
          none="This receipt marks no table row as proven. Read it for the runs it records."
        />
        <Claims heading="Not proven" items={receipt.unproven} none="No list in this receipt." />
      </div>
    </article>
  ));
}
