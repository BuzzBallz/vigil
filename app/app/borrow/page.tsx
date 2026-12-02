import type { ReactNode } from "react";

import riskParams from "../../../risk/out/risk-params.json";
import { OnboardingPanel } from "../../components/borrow/onboarding-panel.tsx";

const LISTED_MINTS = riskParams.hashed.assets
  .filter((asset) => asset.listed === "true")
  .map((asset) => asset.mint);

export default function Borrow(): ReactNode {
  return (
    <section>
      <h2>Open your account and deposit collateral</h2>
      <OnboardingPanel mints={LISTED_MINTS} />
    </section>
  );
}
