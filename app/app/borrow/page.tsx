import type { ReactNode } from "react";

import riskParams from "../../../risk/out/risk-params.json";
import { OnboardingPanel } from "../../components/borrow/onboarding-panel.tsx";
import { DemoBorrow } from "../../components/demo/demo-borrow.tsx";
import { loadClock } from "../../lib/clock.ts";
import { DEMO } from "../../lib/demo.ts";

export const dynamic = "force-dynamic";

const LISTED_MINTS = riskParams.hashed.assets
  .filter((asset) => asset.listed === "true")
  .map((asset) => asset.mint);

export default async function Borrow(): Promise<ReactNode> {
  const source = DEMO ? await loadClock() : null;
  if (source?.status === "ok" && !source.poolDeployed) {
    return <DemoBorrow source={source} serverNow={Math.floor(Date.now() / 1000)} />;
  }
  return (
    <section>
      <h2>Open your account and deposit collateral</h2>
      <OnboardingPanel mints={LISTED_MINTS} />
    </section>
  );
}
