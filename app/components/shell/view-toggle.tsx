"use client";

import { useRouter } from "next/navigation";
import type { ReactNode } from "react";

import { viewCookie } from "../../lib/view.ts";
import type { View } from "../../lib/view.ts";

const LABEL: Readonly<Record<View, string>> = { demo: "Demo", mainnet: "Mainnet" };
const VIEWS: readonly View[] = ["demo", "mainnet"];

/** Demo shows the fictional account; Mainnet reads the chain. The choice is kept in a cookie the server reads. */
export function ViewToggle({ view }: { readonly view: View }): ReactNode {
  const router = useRouter();
  return (
    <div
      className="switch view-switch"
      role="group"
      aria-label="What the app pages show"
      title="Demo: a fictional account on the real weights, nothing is signed or sent. Mainnet: the chain, where the pool is empty since the launch was exited on 7 Dec 2026."
    >
      {VIEWS.map((value) => (
        <button
          key={value}
          type="button"
          aria-pressed={view === value}
          onClick={() => {
            if (value === view) return;
            document.cookie = viewCookie(value);
            router.refresh();
          }}
        >
          {LABEL[value]}
        </button>
      ))}
    </div>
  );
}
