/** The transactions of this browser session, as the terminal lists them. No I/O. */

import { PROGRAM_ERRORS, PROGRAM_ID } from "@vigil/client";

export type ActivityState = "preparing" | "wallet" | "sent" | "confirmed" | "failed" | "demo";

export const ACTIVITY_LABEL: Readonly<Record<ActivityState, string>> = {
  preparing: "Preparing",
  wallet: "Waiting for the wallet",
  sent: "Sent",
  confirmed: "Confirmed",
  failed: "Failed",
  demo: "Done in the demo",
};

export interface ActivityEntry {
  readonly id: number;
  /** Milliseconds. */
  readonly at: number;
  /** Which step: Deposit, Borrow, Buy. */
  readonly step: string;
  /** The amount, as the reader typed it. */
  readonly detail: string;
  readonly state: ActivityState;
  readonly signature: string | null;
  /** The program's refusal when it failed, otherwise what the step answered. */
  readonly note: string | null;
}

export type ActivityEvent =
  | { readonly type: "add"; readonly entry: ActivityEntry }
  | {
      readonly type: "update";
      readonly id: number;
      readonly change: Partial<Omit<ActivityEntry, "id" | "at">>;
    };

const KEPT = 50;

/** Newest first. */
export function activityStep(
  entries: readonly ActivityEntry[],
  event: ActivityEvent,
): readonly ActivityEntry[] {
  if (event.type === "add") {
    return [event.entry, ...entries].slice(0, KEPT);
  }
  return entries.map((entry) => (entry.id === event.id ? { ...entry, ...event.change } : entry));
}

/** A step is still on its way: the ticket waits for it. */
export const inFlight = (entries: readonly ActivityEntry[]): boolean =>
  entries.some(
    (entry) => entry.state === "preparing" || entry.state === "wallet" || entry.state === "sent",
  );

const MAX_NOTE = 220;
const clip = (text: string): string =>
  text.length <= MAX_NOTE ? text : `${text.slice(0, MAX_NOTE - 1)}…`;

const vigilError = (code: number): string | null => {
  const name = PROGRAM_ERRORS[code];
  return name === undefined ? null : `${name} (${String(code)})`;
};

/**
 * Why a step failed, in the program's own words when it said them: the name and number of a
 * Vigil error, another program's raw code, or the message as it came.
 */
export function explainFailure(error: unknown): string {
  const text = (error instanceof Error ? error.message : String(error)).replace(/^Error: /, "");
  const anchor = /Error Code: (\w+)\. Error Number: (\d+)\. Error Message: (.+?)\.?(?: \||$)/.exec(
    text,
  );
  if (anchor !== null) {
    return clip(`${anchor[1] ?? ""} (${anchor[2] ?? ""}): ${anchor[3] ?? ""}`);
  }
  const custom = /Program (\w{32,44}) failed: custom program error: 0x([0-9a-fA-F]+)/.exec(text);
  if (custom !== null) {
    const [, program = "", hex = "0"] = custom;
    const code = Number.parseInt(hex, 16);
    const named = program === PROGRAM_ID ? vigilError(code) : null;
    return (
      named ?? `Program ${program.slice(0, 4)}…${program.slice(-4)} refused: error ${String(code)}`
    );
  }
  return clip(text);
}

const plain = (value: unknown): string =>
  JSON.stringify(value, (_key, item: unknown) => (typeof item === "bigint" ? Number(item) : item));

/** The `err` of a signature status, as a line: which instruction, which error. */
export function describeTransactionError(err: unknown): string {
  if (typeof err === "string") return err;
  if (typeof err === "object" && err !== null && "InstructionError" in err) {
    const detail = (err as { readonly InstructionError: unknown }).InstructionError;
    if (Array.isArray(detail) && detail.length === 2) {
      const [index, reason] = detail as [unknown, unknown];
      const at = `instruction ${String(Number(index))}`;
      if (typeof reason === "object" && reason !== null && "Custom" in reason) {
        const code = Number((reason as { readonly Custom: unknown }).Custom);
        const named = vigilError(code);
        return named === null
          ? `${at}, custom error ${String(code)}`
          : `${at}, custom error ${String(code)} (${PROGRAM_ERRORS[code] ?? ""} in Vigil's errors)`;
      }
      return `${at}, ${typeof reason === "string" ? reason : plain(reason)}`;
    }
  }
  return plain(err);
}
