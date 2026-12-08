import type { Metadata } from "next";
import type { ReactNode } from "react";

import { DemoDesk } from "../../components/desk/demo-desk.tsx";
import { RealDesk } from "../../components/desk/real-desk.tsx";
import { loadClock } from "../../lib/clock.ts";
import { fetchListing } from "../../lib/desk.ts";
import type { DeskListing } from "../../lib/desk.ts";
import { riskParams } from "../../lib/risk-params.ts";
import { currentView } from "../../lib/view-server.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Borrow" };

const LISTED_MINTS = riskParams.hashed.assets
  .filter((asset) => asset.listed === "true")
  .map((asset) => asset.mint);

/** Null when the pool cannot be read: the terminal then shows no mark, and says the chain was not read. */
async function loadListing(): Promise<DeskListing | null> {
  try {
    return await fetchListing(LISTED_MINTS);
  } catch {
    // Not fatal: the page reads the pool again from the browser once a wallet connects.
    return null;
  }
}

export default async function Borrow(): Promise<ReactNode> {
  const [clock, listing, view] = await Promise.all([loadClock(), loadListing(), currentView()]);
  const serverNow = Math.floor(Date.now() / 1000);
  if (view === "demo" && clock.status === "ok") {
    return <DemoDesk source={clock} listing={listing} serverNow={serverNow} />;
  }
  return (
    <RealDesk
      mints={LISTED_MINTS}
      source={{
        calendar: clock.status === "ok" ? clock.calendar : null,
        assets: clock.status === "ok" ? clock.assets : [],
        listing,
      }}
      serverNow={serverNow}
    />
  );
}
