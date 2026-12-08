import type { Metadata } from "next";
import Link from "next/link";
import type { ReactNode } from "react";

import { LandingChart } from "../components/landing/landing-chart.tsx";
import { LandingHero, LiveLine } from "../components/landing/landing-live.tsx";
import { LaunchPanel } from "../components/terminal/launch-panel.tsx";
import { loadClock } from "../lib/clock.ts";
import { loadLaunch } from "../lib/launch-figures.ts";

export const dynamic = "force-dynamic";

const SENTENCE =
  "Borrow USDC against tokenized stocks. Your limit follows the market's clock. When a lower limit would leave the loan short, the program hedges your collateral instead of selling it.";

export const metadata: Metadata = { title: "Vigil", description: SENTENCE };

const STEPS = [
  "Deposit a stock token.",
  "Borrow USDC.",
  "The limit moves with the session. When a lower limit would leave the loan short, the program hedges instead of selling.",
] as const;

const LIMITS = [
  "Not audited.",
  "The pool is capped.",
  "Only allowlisted wallets can use it.",
  "Not available in the US, Canada or UK.",
  "Not proven yet: independent users, large sizes, hedges sent without a human.",
] as const;

function OpenApp(): ReactNode {
  return (
    <p className="actions">
      <Link className="button primary" href="/app">
        Open app
      </Link>
    </p>
  );
}

export default async function Landing(): Promise<ReactNode> {
  const [source, launch] = await Promise.all([loadClock(), loadLaunch()]);
  const serverNow = Math.floor(Date.now() / 1000);
  const ready = source.status === "ok" ? source : null;
  const asset = ready?.assets[0];
  return (
    <div className="land play">
      <section className="land-hero">
        <div>
          <h1>Borrow against stocks, around the clock</h1>
          <p className="lead">{SENTENCE}</p>
          <OpenApp />
          <p>
            <Link href="/borrow">Try the terminal on a demo account</Link>
            {" · "}
            <Link href="/judge">Read the launch without a wallet</Link>
          </p>
        </div>
        <div className="land-dial">
          {ready === null ? (
            <p className="error">Clock not available: no session is assumed.</p>
          ) : (
            <LandingHero calendar={ready.calendar} serverNow={serverNow} />
          )}
        </div>
      </section>

      <section>
        <h2>Right now</h2>
        {ready === null ? (
          <p className="error">Not available: the clock cannot be read.</p>
        ) : (
          <LiveLine calendar={ready.calendar} serverNow={serverNow} />
        )}
      </section>

      <section>
        <h2>How it works</h2>
        <ol className="steps">
          {STEPS.map((step) => (
            <li key={step}>{step}</li>
          ))}
        </ol>
        {ready !== null && asset !== undefined && (
          <>
            <p className="muted">Borrow limit of a $1,000 {asset.token} position, over a week.</p>
            <LandingChart calendar={ready.calendar} weights={asset.weights} serverNow={serverNow} />
          </>
        )}
      </section>

      <section>
        <h2>On mainnet</h2>
        <p className="muted">
          A guarded launch ran from 4 to 7 December, with tiny sizes: 12 USDC lent, 4 borrowed
          against TSLAx. The program opened a short on the TSLA perp on Friday and closed it on
          Monday, after TSLA had fallen since Friday: the short returned 0.713688 USDC more than the
          margin it took. One wallet played every role. The pool is empty now.
        </p>
        <LaunchPanel launch={launch} />
      </section>

      <section>
        <h2>Limits</h2>
        <ul>
          {LIMITS.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
        <p>
          <Link href="/judge">Read the receipts</Link>
        </p>
      </section>

      <section>
        <h2>Try it</h2>
        <OpenApp />
      </section>
    </div>
  );
}
