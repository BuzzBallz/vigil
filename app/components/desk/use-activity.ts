"use client";

import type { Address, Instruction } from "@solana/kit";
import { useCallback, useRef, useState } from "react";

import { activityStep, explainFailure, inFlight } from "../../lib/activity.ts";
import type { ActivityEntry } from "../../lib/activity.ts";
import { sendInstructions, waitForConfirmation } from "../../lib/send.ts";
import type { useConnection } from "../wallet.tsx";

type Connection = NonNullable<ReturnType<typeof useConnection>>;

/** What a step asks the wallet to sign, built when the step is submitted. */
export interface Prepared {
  readonly instructions: readonly Instruction[];
  readonly lookupTables?: readonly Address[];
  /** What the step found while preparing: the limit an order carries, the swap's floor. */
  readonly note?: string;
}

export interface Step {
  readonly step: string;
  readonly detail: string;
}

export interface Activity {
  readonly entries: readonly ActivityEntry[];
  /** A step is being prepared, signed or confirmed: the ticket waits for it. */
  readonly busy: boolean;
  /**
   * One transaction, from the form to the cluster: prepare, simulate, have the wallet sign and
   * send, wait for the confirmation, then read the figures again. Resolves true once confirmed.
   */
  readonly send: (
    step: Step,
    connection: Connection,
    feePayer: Address,
    prepare: () => Promise<Prepared>,
  ) => Promise<boolean>;
  /** A step of the demo: applied to the fictional book at once, or refused. */
  readonly record: (step: Step, result: { readonly ok: boolean; readonly message: string }) => void;
}

/** The steps of this browser session, newest first. `onConfirmed` reads the chain again. */
export function useActivity(onConfirmed: () => Promise<void>): Activity {
  const [entries, setEntries] = useState<readonly ActivityEntry[]>([]);
  const nextId = useRef(1);

  const add = useCallback((step: Step, state: ActivityEntry["state"], note: string | null) => {
    const id = nextId.current++;
    setEntries((current) =>
      activityStep(current, {
        type: "add",
        entry: { id, at: Date.now(), ...step, state, signature: null, note },
      }),
    );
    return id;
  }, []);

  const send = useCallback<Activity["send"]>(
    async (step, connection, feePayer, prepare) => {
      const id = add(step, "preparing", null);
      const update = (change: Partial<Omit<ActivityEntry, "id" | "at">>): void => {
        setEntries((current) => activityStep(current, { type: "update", id, change }));
      };
      try {
        const prepared = await prepare();
        update({ state: "wallet", note: prepared.note ?? null });
        const signature = await sendInstructions(
          connection.wallet,
          connection.account,
          feePayer,
          prepared.instructions,
          prepared.lookupTables ?? [],
        );
        // The figures are read again only once the cluster confirms: read at once, they are the old ones.
        update({ state: "sent", signature });
        await waitForConfirmation(signature);
        update({ state: "confirmed" });
      } catch (error: unknown) {
        update({ state: "failed", note: explainFailure(error) });
        return false;
      }
      await onConfirmed();
      return true;
    },
    [add, onConfirmed],
  );

  const record = useCallback<Activity["record"]>(
    (step, result) => {
      add(step, result.ok ? "demo" : "failed", result.message);
    },
    [add],
  );

  return { entries, busy: inFlight(entries), send, record };
}
