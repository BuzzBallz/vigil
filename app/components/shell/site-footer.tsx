"use client";

import { sessionState } from "@vigil/client";
import type { Calendar } from "@vigil/client";
import { usePathname } from "next/navigation";
import type { ReactNode } from "react";

import { DEMO } from "../../lib/demo.ts";
import { formatNewYork } from "../../lib/format.ts";
import { useNow } from "../use-now.ts";

/** The legal line on every page; on the app pages also the session, New York time and cluster. */
export function SiteFooter({
  calendar,
  serverNow,
}: {
  readonly calendar: Calendar | null;
  readonly serverNow: number;
}): ReactNode {
  const now = useNow(serverNow);
  const path = usePathname();
  const session = calendar === null ? null : sessionState(calendar, now)?.session;
  return (
    <footer className="site-footer">
      <div className="bar">
        <p>
          {path !== "/" && (
            <span className="status figures">
              <span className="dot" data-session={session ?? "NONE"} aria-hidden="true" />
              {session ?? "No session"} · {formatNewYork(now)} · {DEMO ? "Demo data" : "Mainnet"}
              {" · "}
            </span>
          )}
          Not available in the US, Canada or UK. Pool capped and allowlisted. Unaudited.{" "}
          <button type="button" className="link" popoverTarget="legal">
            Details
          </button>
        </p>
        <div id="legal" popover="auto" className="panel">
          <h2>Who this is not for</h2>
          <p>
            Not offered to residents of the United States, Canada or the United Kingdom (Phoenix).
            The token issuers add their own exclusions: Backpack also excludes Japan and the United
            Arab Emirates, Ondo excludes Canada and a sanctions list, and all three issuers exclude
            the United States.
          </p>
          <p>The pool is allowlisted and capped by the program. The code is not audited.</p>
          <button type="button" popoverTarget="legal" popoverTargetAction="hide">
            Close
          </button>
        </div>
      </div>
    </footer>
  );
}
