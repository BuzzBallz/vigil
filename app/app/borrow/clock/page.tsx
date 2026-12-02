import type { ReactNode } from "react";

import { ClockPanel } from "../../../components/clock/clock-panel.tsx";

export default function Clock(): ReactNode {
  return (
    <section>
      <h2>Buying power and the exit clock</h2>
      <ClockPanel />
    </section>
  );
}
