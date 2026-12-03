"use client";

import { createContext, useContext, useState } from "react";
import type { Dispatch, ReactNode, SetStateAction } from "react";

import type { DemoBook } from "../../lib/demo.ts";

type Slot = readonly [DemoBook | null, Dispatch<SetStateAction<DemoBook | null>>];

const DemoContext = createContext<Slot>([null, () => undefined]);

/** One fictional book for the whole visit: it survives navigation and is lost on reload. */
export function DemoProvider({ children }: { readonly children: ReactNode }): ReactNode {
  const slot = useState<DemoBook | null>(null);
  return <DemoContext value={slot}>{children}</DemoContext>;
}

/** The book, or `initial` while nothing has been done yet. */
export function useDemoBook(
  initial: DemoBook,
): readonly [DemoBook, (book: DemoBook | null) => void] {
  const [book, setBook] = useContext(DemoContext);
  return [book ?? initial, setBook];
}
