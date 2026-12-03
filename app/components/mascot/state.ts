import type { Session } from "@vigil/client";

export type MascotState = "relaxed" | "lamp" | "alert" | "worried" | "asleep" | "neutral";

/** What the connected wallet has: no wallet, nothing to watch, or an account. */
export type Watched = "no-wallet" | "nothing" | "covered" | "uncovered";

/** One state per situation; the serious ones win over the pleasant ones. */
export function mascotState(session: Session | null, pre: boolean, watched: Watched): MascotState {
  if (session === null) return "neutral";
  if (watched === "uncovered") return "worried";
  if (pre) return "alert";
  if (watched === "nothing") return "asleep";
  return session === "NIGHT" || session === "WEEKEND" ? "lamp" : "relaxed";
}

export const MASCOT_LABEL: Readonly<Record<MascotState, string>> = {
  relaxed: "Vigil, relaxed",
  lamp: "Vigil, lamp on",
  alert: "Vigil, alert",
  worried: "Vigil, worried",
  asleep: "Vigil, asleep",
  neutral: "Vigil",
};
