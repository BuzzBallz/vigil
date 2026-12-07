"use client";

import { useState } from "react";
import type { ReactNode } from "react";

const TABS = ["Week", "Account", "Launch", "Sources"] as const;
export type TabName = (typeof TABS)[number];

/** Four views of one panel; arrow keys move between them. */
export function Tabs({
  panels,
}: {
  readonly panels: Readonly<Record<TabName, ReactNode>>;
}): ReactNode {
  const [tab, setTab] = useState<TabName>("Week");
  return (
    <div className="tabs">
      <div role="tablist" aria-label="Details">
        {TABS.map((name, index) => (
          <button
            key={name}
            id={`tab-${name}`}
            type="button"
            role="tab"
            aria-selected={tab === name}
            aria-controls={`panel-${name}`}
            tabIndex={tab === name ? 0 : -1}
            onClick={() => {
              setTab(name);
            }}
            onKeyDown={(event) => {
              const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
              if (step === 0) return;
              const next = TABS[(index + step + TABS.length) % TABS.length];
              if (next === undefined) return;
              setTab(next);
              document.getElementById(`tab-${next}`)?.focus();
            }}
          >
            {name}
          </button>
        ))}
      </div>
      <div id={`panel-${tab}`} role="tabpanel" aria-labelledby={`tab-${tab}`} className="tab-body">
        {panels[tab]}
      </div>
    </div>
  );
}
