"use client";

import { useEffect, useRef } from "react";
import type { ReactNode } from "react";

import { MASCOT_LABEL } from "./state.ts";
import type { MascotState } from "./state.ts";
import { EYE_LEFT, EYE_RIGHT, HAT } from "./symbol.ts";

const FOLLOWS: readonly MascotState[] = ["relaxed", "lamp", "alert"];

/** Shifts the eyes a little towards the pointer, in the symbol's own units. */
function useGaze(active: boolean): React.RefObject<SVGGElement | null> {
  const eyes = useRef<SVGGElement>(null);
  useEffect(() => {
    const allowed = window.matchMedia(
      "(hover: hover) and (pointer: fine) and (prefers-reduced-motion: no-preference)",
    );
    const node = eyes.current;
    if (!active || node === null || !allowed.matches) return;
    const look = (event: PointerEvent): void => {
      const box = node.getBoundingClientRect();
      const x = event.clientX - (box.left + box.width / 2);
      const y = event.clientY - (box.top + box.height / 2);
      const reach = Math.min(1, Math.hypot(x, y) / 300) / (Math.hypot(x, y) || 1);
      node.style.transform = `translate(${String(x * reach * 18)}px, ${String(y * reach * 10)}px)`;
    };
    window.addEventListener("pointermove", look);
    return () => {
      window.removeEventListener("pointermove", look);
      node.style.transform = "";
    };
  }, [active]);
  return eyes;
}

function Eyes({ state }: { readonly state: MascotState }): ReactNode {
  if (state === "asleep") {
    return <path className="mascot-shut" d="M360 468q77 44 154 0M584 468q77 44 154 0" />;
  }
  const tilt = state === "worried" ? 14 : 0;
  return (
    <>
      <path d={EYE_LEFT} transform={`rotate(${String(-tilt)} 437 480)`} />
      <path d={EYE_RIGHT} transform={`rotate(${String(tilt)} 661 480)`} />
    </>
  );
}

function Props({ state }: { readonly state: MascotState }): ReactNode {
  switch (state) {
    case "lamp":
      return (
        <g className="mascot-lamp">
          <path className="mascot-line" d="M1040 330a35 35 0 0 1 70 0" />
          <rect className="mascot-light" x="1022" y="340" width="106" height="150" rx="40" />
          <path className="mascot-solid" d="M1010 480h130v45h-130z" />
        </g>
      );
    case "alert":
      return <path className="mascot-line" d="M505-60v-80M330-30l-45-65M680-30l45-65" />;
    case "worried":
      return <path className="mascot-solid" d="M900 90q70 100 0 130q-70-30 0-130z" />;
    case "asleep":
      return <path className="mascot-line" d="M860 130h90l-90 90h90M1010-60h120l-120 120h120" />;
    case "relaxed":
    case "neutral":
      return null;
  }
}

/** The symbol as a character, for scenes only: the header logo never changes. */
export function Mascot({ state }: { readonly state: MascotState }): ReactNode {
  const eyes = useGaze(FOLLOWS.includes(state));
  return (
    <svg
      className="mascot"
      data-state={state}
      viewBox="-150 -170 1300 730"
      role="img"
      aria-label={MASCOT_LABEL[state]}
    >
      <path className="mascot-solid" d={HAT} />
      <g ref={eyes} className="mascot-gaze">
        <g className="mascot-eyes">
          <Eyes state={state} />
        </g>
      </g>
      <Props state={state} />
    </svg>
  );
}
