"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import type { ReactNode } from "react";

import { WalletButton } from "../wallet.tsx";
import type { View } from "../../lib/view.ts";
import { ThemeToggle } from "./theme-toggle.tsx";
import { ViewToggle } from "./view-toggle.tsx";

const PAGES = [
  ["/app", "Clock"],
  ["/judge", "Judge mode"],
  ["/borrow", "Borrow"],
  ["/risk", "Risk"],
  ["/lend", "Lend"],
] as const;

export function SiteHeader({
  choice,
  view,
}: {
  readonly choice: "auto" | "light" | "dark";
  readonly view: View;
}): ReactNode {
  const path = usePathname();
  if (path === "/") {
    return (
      <header className="site-header">
        <div className="bar landing-bar">
          <Link href="/" className="logo" aria-label="Vigil, home">
            <img
              className="on-cream"
              src="/brand/vigil-lockup-ink.svg"
              alt=""
              width={104}
              height={38}
            />
            <img
              className="on-ink"
              src="/brand/vigil-lockup-cream.svg"
              alt=""
              width={104}
              height={38}
            />
          </Link>
          <div className="header-tools">
            <ThemeToggle choice={choice} />
            <Link href="/app" className="button open-app">
              Open app
            </Link>
          </div>
        </div>
      </header>
    );
  }
  return (
    <header className="site-header">
      <div className="bar">
        <Link href="/" className="logo" aria-label="Vigil, home">
          <img
            className="on-cream"
            src="/brand/vigil-lockup-ink.svg"
            alt=""
            width={104}
            height={38}
          />
          <img
            className="on-ink"
            src="/brand/vigil-lockup-cream.svg"
            alt=""
            width={104}
            height={38}
          />
        </Link>
        <nav aria-label="Main">
          {PAGES.map(([href, label]) => (
            <Link key={href} href={href} aria-current={path === href ? "page" : undefined}>
              {label}
            </Link>
          ))}
        </nav>
        <div className="header-tools">
          <ViewToggle view={view} />
          <ThemeToggle choice={choice} />
          <WalletButton />
        </div>
      </div>
    </header>
  );
}
