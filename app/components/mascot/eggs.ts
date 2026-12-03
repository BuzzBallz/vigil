import type { MascotState } from "./state.ts";

export interface Egg {
  readonly pose: MascotState;
  readonly says: string;
}

/** Words to type anywhere outside a field. */
export const WORDS: Readonly<Record<string, Egg>> = {
  gm: { pose: "wink", says: "gm" },
  gn: { pose: "asleep", says: "gn" },
  coffee: { pose: "coffee", says: "Refill." },
  lamp: { pose: "lamp", says: "Lights on." },
  boo: { pose: "alert", says: "!" },
  party: { pose: "party", says: "Closing bell!" },
  cool: { pose: "shades", says: "Deal with it." },
  vigil: { pose: "wink", says: "That's me." },
  weekend: { pose: "shades", says: "Markets closed. Not me." },
};

/** What each tap on the character brings, in turn: phones have no words to type. */
export const TAPS: readonly Egg[] = [
  { pose: "wink", says: "Hey." },
  { pose: "coffee", says: "Want one?" },
  { pose: "shades", says: "Undercover." },
  { pose: "alert", says: "Did the bell ring?" },
  { pose: "party", says: "You found me." },
  { pose: "asleep", says: "Five more minutes." },
  { pose: "lamp", says: "Still watching." },
];

export const KONAMI =
  "arrowup arrowup arrowdown arrowdown arrowleft arrowright arrowleft arrowright b a";

/** The egg whose word the typing just ended on. */
export function typedEgg(typed: string): Egg | null {
  const word = Object.keys(WORDS).find((candidate) => typed.endsWith(candidate));
  return word === undefined ? null : (WORDS[word] ?? null);
}
