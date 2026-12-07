import Link from "next/link";
import type { ReactNode } from "react";

export default function NotFound(): ReactNode {
  return (
    <div className="margin-figure">
      <img className="on-cream" src="/brand/vigil-symbol-ink.svg" alt="" width={128} height={69} />
      <img className="on-ink" src="/brand/vigil-symbol-cream.svg" alt="" width={128} height={69} />
      <div>
        <h1>Nothing here</h1>
        <p>
          This page does not exist. <Link href="/app">Back to the clock</Link>.
        </p>
      </div>
    </div>
  );
}
