"use client";

import { sessionState } from "@vigil/client";
import type { Calendar } from "@vigil/client";
import { useEffect } from "react";
import type { ReactNode } from "react";

import { themeFor } from "../../lib/clock.ts";
import { formatCountdown, formatNewYork } from "../../lib/format.ts";
import { Dial } from "../clock/dial.tsx";
import { Roll } from "../clock/roll.tsx";
import { SESSION_COPY } from "../clock/session-copy.ts";
import { Mascot } from "../mascot/mascot.tsx";
import { mascotState } from "../mascot/state.ts";
import { useNow } from "../use-now.ts";

/** The character inside the dial, and the session read the way the app reads it. */
export function LandingHero({
  calendar,
  serverNow,
}: {
  readonly calendar: Calendar;
  readonly serverNow: number;
}): ReactNode {
  const now = useNow(serverNow);
  const state = sessionState(calendar, now);
  const theme = themeFor(state?.session);
  useEffect(() => {
    if (document.documentElement.dataset["locked"] === undefined)
      document.documentElement.dataset["theme"] = theme;
  }, [theme]);
  return (
    <Dial calendar={calendar} now={now} onPreview={() => undefined}>
      <Mascot
        state={state === null ? "neutral" : mascotState(state.session, state.pre, "no-wallet")}
      />
    </Dial>
  );
}

/** One line: the session now and the time to the next one. Never assumes a session. */
export function LiveLine({
  calendar,
  serverNow,
}: {
  readonly calendar: Calendar;
  readonly serverNow: number;
}): ReactNode {
  const now = useNow(serverNow);
  const state = sessionState(calendar, now);
  if (state === null) {
    return (
      <p className="error">Session not available: the calendar does not cover this instant.</p>
    );
  }
  return (
    <p className="live-line">
      <span className="chip lamp">{state.session}</span> {SESSION_COPY[state.nextSession].name} in{" "}
      <strong className="figures">
        <Roll text={formatCountdown(state.nextBoundary - now)} />
      </strong>{" "}
      <span className="muted figures">{formatNewYork(state.nextBoundary)}</span>
    </p>
  );
}
