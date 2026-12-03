"use client";

import { sessionState } from "@vigil/client";
import type { Session } from "@vigil/client";
import Link from "next/link";
import type { ReactNode } from "react";

import type { ClockSource } from "../../lib/clock.ts";
import { demoAccount, startingBook } from "../../lib/demo.ts";
import { formatUsd } from "../../lib/format.ts";
import { accountFigures, Figures } from "../clock/figures.tsx";
import { useNow } from "../use-now.ts";
import { useDemoBook } from "./demo-book.tsx";

type Ready = Extract<ClockSource, { status: "ok" }>;

/** What an account lookup shows, on the fictional account the visitor can change on Borrow. */
export function DemoLookup({
  source,
  serverNow,
  night,
}: {
  readonly source: Ready;
  readonly serverNow: number;
  readonly night: Session | null;
}): ReactNode {
  const now = useNow(serverNow);
  const [book] = useDemoBook(startingBook(source.assets[0]?.mint ?? ""));
  const state = sessionState(source.calendar, now);
  if (state === null) {
    return <p className="error">The calendar does not cover this instant.</p>;
  }
  const account = demoAccount(book, source.assets, state);
  return (
    <>
      <p className="chip">Demo account, fictional</p>
      <Figures
        figures={accountFigures(account, night).map((figure, index) =>
          index === 0 ? { ...figure, note: "fictional account, real weights" } : figure,
        )}
      />
      <p>
        Debt <span className="figures">{formatUsd(book.debt)}</span>, healthy at maintenance:{" "}
        <strong>{account.NOW.healthy ? "yes" : "no"}</strong>.{" "}
        <Link href="/borrow">Change it on Borrow</Link>.
      </p>
    </>
  );
}
