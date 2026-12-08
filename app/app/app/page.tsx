import type { ReactNode } from "react";

import { ClockBoard } from "../../components/clock/clock-board.tsx";
import { loadClock } from "../../lib/clock.ts";
import { loadLaunch } from "../../lib/launch-figures.ts";
import { currentView } from "../../lib/view-server.ts";

// The clock is read on every request: the page shows live state.
export const dynamic = "force-dynamic";

export default async function Home(): Promise<ReactNode> {
  const source = await loadClock();
  if (source.status === "unavailable") {
    return (
      <>
        <h1>Clock not available</h1>
        <p className="error">{source.reason}</p>
        <p>No session is assumed while the chain cannot be read.</p>
      </>
    );
  }
  return (
    <ClockBoard
      source={source}
      serverNow={Math.floor(Date.now() / 1000)}
      launch={await loadLaunch()}
      demoView={(await currentView()) === "demo"}
    />
  );
}
