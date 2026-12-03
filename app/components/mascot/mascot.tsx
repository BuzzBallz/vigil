"use client";

import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";

import { dozes, MASCOT_LABEL } from "./state.ts";
import type { MascotState } from "./state.ts";
import { EYE_LEFT, EYE_RIGHT, HAT } from "./symbol.ts";

const FOLLOWS: readonly MascotState[] = ["relaxed", "coffee", "lamp", "alert"];
const DOZE_AFTER_MS = 20_000;
const WAKERS = ["pointermove", "pointerdown", "keydown", "scroll"] as const;

/** True after a while without a sign of the visitor. */
function useDoze(active: boolean): boolean {
  const [dozing, setDozing] = useState(false);
  useEffect(() => {
    if (!active) return;
    let timer = 0;
    const wake = (): void => {
      setDozing(false);
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        setDozing(true);
      }, DOZE_AFTER_MS);
    };
    timer = window.setTimeout(() => {
      setDozing(true);
    }, DOZE_AFTER_MS);
    for (const name of WAKERS) window.addEventListener(name, wake, { passive: true });
    return () => {
      window.clearTimeout(timer);
      for (const name of WAKERS) window.removeEventListener(name, wake);
      setDozing(false);
    };
  }, [active]);
  return dozing;
}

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
    case "coffee":
      return (
        <g transform="translate(0 -80)">
          <path
            className="mascot-solid"
            d="M1005 400h110v85a40 40 0 0 1-40 40h-30a40 40 0 0 1-40-40z"
          />
          <path className="mascot-line" d="M1115 420q50 10 0 65" />
          <path
            className="mascot-line mascot-steam"
            d="M1035 340q-28-35 0-70M1088 340q-28-35 0-70"
          />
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
export function Mascot({ state: awake }: { readonly state: MascotState }): ReactNode {
  const state = useDoze(dozes(awake)) ? "asleep" : awake;
  const eyes = useGaze(FOLLOWS.includes(state));
  return (
    <svg
      className="mascot"
      data-state={state}
      viewBox="-150 -170 1300 730"
      role="img"
      aria-label={MASCOT_LABEL[state]}
    >
      <g className="mascot-body">
        <path className="mascot-solid" d={HAT} />
        <g ref={eyes} className="mascot-gaze">
          <g className="mascot-eyes">
            <Eyes state={state} />
          </g>
        </g>
      </g>
      <Props state={state} />
    </svg>
  );
}
