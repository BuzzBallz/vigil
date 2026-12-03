"use client";

import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";

import { DREAMS, KONAMI, SOLO, TAPS, typedEgg } from "./eggs.ts";
import type { Egg } from "./eggs.ts";
import { dozes, MASCOT_LABEL } from "./state.ts";
import type { MascotState } from "./state.ts";
import { EYE_LEFT, EYE_RIGHT, HAT } from "./symbol.ts";

const FOLLOWS: readonly MascotState[] = ["relaxed", "coffee", "lamp", "alert"];
const EGG_MS = 4_000;
const ANTIC_EVERY_MS = 8_000;
const FLIP_MS = 10_000;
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

/** Secret words, the old cheat code, and a note left on the tab while the visitor is away. */
function useEggs(active: boolean, sleeping: boolean): readonly [Egg | null, () => void] {
  const [egg, setEgg] = useState<Egg | null>(null);
  const taps = useRef(0);
  const antics = useRef(0);
  useEffect(() => {
    if (!active || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const acts = sleeping ? DREAMS : SOLO;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      const act = acts[antics.current % acts.length] ?? null;
      antics.current += 1;
      // Never over something the visitor just asked for.
      setEgg((current) => current ?? act);
    }, ANTIC_EVERY_MS);
    return () => {
      window.clearInterval(timer);
    };
  }, [active, sleeping]);
  useEffect(() => {
    if (egg === null) return;
    const timer = window.setTimeout(() => {
      setEgg(null);
    }, EGG_MS);
    return () => {
      window.clearTimeout(timer);
    };
  }, [egg]);
  useEffect(() => {
    if (!active) return;
    let typed = "";
    let keys: string[] = [];
    let flipped = 0;
    let title = "";
    const root = document.documentElement;
    const flip = (): void => {
      root.dataset["theme"] = root.dataset["theme"] === "dark" ? "light" : "dark";
    };
    const press = (event: KeyboardEvent): void => {
      const field = event.target instanceof Element && event.target.closest("input, textarea");
      if (field || event.ctrlKey || event.metaKey || event.altKey) return;
      const key = event.key.toLowerCase();
      keys = [...keys, key].slice(-10);
      if (keys.join(" ") === KONAMI && flipped === 0) {
        flip();
        flipped = window.setTimeout(() => {
          flip();
          flipped = 0;
        }, FLIP_MS);
        setEgg({ pose: "party", says: "Day for night." });
        return;
      }
      if (key.length !== 1) return;
      typed = (typed + key).slice(-12);
      const found = typedEgg(typed);
      if (found === null) return;
      typed = "";
      setEgg(found);
    };
    const away = (): void => {
      if (document.hidden) {
        title = document.title;
        document.title = "Vigil is still watching";
      } else if (title !== "") {
        document.title = title;
      }
    };
    window.addEventListener("keydown", press);
    document.addEventListener("visibilitychange", away);
    return () => {
      window.removeEventListener("keydown", press);
      document.removeEventListener("visibilitychange", away);
      if (flipped !== 0) {
        window.clearTimeout(flipped);
        flip();
      }
    };
  }, [active]);
  const tap = (): void => {
    setEgg(TAPS[taps.current % TAPS.length] ?? null);
    taps.current += 1;
  };
  return [active ? egg : null, tap];
}

function Eyes({ state }: { readonly state: MascotState }): ReactNode {
  if (state === "asleep") {
    return <path className="mascot-shut" d="M360 468q77 44 154 0M584 468q77 44 154 0" />;
  }
  if (state === "wink") {
    return (
      <>
        <path d={EYE_LEFT} />
        <path className="mascot-shut" d="M584 468q77 44 154 0" />
      </>
    );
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
    case "shades":
      return (
        <path
          className="mascot-shades"
          d="M335 435h215l-30 90h-155zM578 435h215l-30 90h-155zM550 450h28"
        />
      );
    case "party":
      return (
        <path
          className="mascot-line mascot-confetti"
          d="M120 20l30 50M260-90v55M470-130l-25 50M720-120l30 55M880-30l-45 40M1000 130h60M60 190h-60"
        />
      );
    case "relaxed":
    case "wink":
    case "neutral":
      return null;
  }
}

/** The symbol as a character, for scenes only: the header logo never changes. */
export function Mascot({ state: awake }: { readonly state: MascotState }): ReactNode {
  const dozing = useDoze(dozes(awake));
  // No jokes while there is something to warn about.
  const playful = dozes(awake) || awake === "asleep";
  const [egg, tap] = useEggs(playful, dozing || awake === "asleep");
  const state = egg?.pose ?? (dozing ? "asleep" : awake);
  const eyes = useGaze(FOLLOWS.includes(state));
  const drawing = (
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
  if (!playful) return drawing;
  return (
    <button type="button" className="mascot-poke" title="Poke me" onClick={tap}>
      {drawing}
      <span className="mascot-says">{egg?.says}</span>
    </button>
  );
}
