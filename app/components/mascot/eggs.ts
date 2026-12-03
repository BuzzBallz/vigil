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

/** What it gets up to when left alone, in turn. */
export const SOLO: readonly Egg[] = [
  { pose: "wink", says: "Still here." },
  { pose: "coffee", says: "Sip." },
  { pose: "lamp", says: "Checking the doors." },
  { pose: "alert", says: "Heard something." },
  { pose: "shades", says: "Just watching." },
  { pose: "party", says: "No reason." },
];

export const DREAMS: readonly Egg[] = [
  { pose: "asleep", says: "Dreaming of 09:30." },
  { pose: "asleep", says: "Counting sheep, not tokens." },
  { pose: "asleep", says: "Wake me at the bell." },
  { pose: "asleep", says: "Mm, weekend." },
];

export const KONAMI =
  "arrowup arrowup arrowdown arrowdown arrowleft arrowright arrowleft arrowright b a";

/** The egg whose word the typing just ended on. */
export function typedEgg(typed: string): Egg | null {
  const word = Object.keys(WORDS).find((candidate) => typed.endsWith(candidate));
  return word === undefined ? null : (WORDS[word] ?? null);
}
