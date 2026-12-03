import type { Session } from "@vigil/client";

export type MascotState =
  | "relaxed"
  | "coffee"
  | "lamp"
  | "alert"
  | "worried"
  | "asleep"
  | "neutral"
  | "wink"
  | "shades"
  | "party";

/** What the connected wallet has: no wallet, nothing to watch, or an account. */
export type Watched = "no-wallet" | "nothing" | "covered" | "uncovered";

/** One state per situation; the serious ones win over the pleasant ones. */
export function mascotState(session: Session | null, pre: boolean, watched: Watched): MascotState {
  if (session === null) return "neutral";
  if (watched === "uncovered") return "worried";
  if (pre) return "alert";
  if (watched === "nothing" || (watched === "no-wallet" && session === "WEEKEND")) return "asleep";
  if (session === "NIGHT" || session === "WEEKEND") return "lamp";
  return session === "EXTENDED" ? "coffee" : "relaxed";
}

/** The calm poses nod off when nobody is around; a warning never does. */
export const dozes = (state: MascotState): boolean =>
  state === "relaxed" || state === "coffee" || state === "lamp";

export const MASCOT_LABEL: Readonly<Record<MascotState, string>> = {
  relaxed: "Vigil, relaxed",
  coffee: "Vigil, having a coffee",
  lamp: "Vigil, lamp on",
  alert: "Vigil, alert",
  worried: "Vigil, worried",
  asleep: "Vigil, asleep",
  neutral: "Vigil",
  wink: "Vigil, winking",
  shades: "Vigil, in sunglasses",
  party: "Vigil, celebrating",
};
