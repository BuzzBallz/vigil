import { readFile } from "node:fs/promises";
import path from "node:path";

/** Receipt files and the plain title shown for each: the documents keep their working titles. */
const RECEIPTS = {
  "collateral-side": "Collateral: registry, calendar, escrow, allowlist",
  valuation: "Valuation",
  pool: "Lender pool",
  health: "Health and borrowing",
  hedge: "Automatic hedge and carry floor",
  recovery: "Recovery and liquidation",
  unwind: "Sell collateral to repay",
  operator: "Operator tool and deploy steps",
  "g0-local": "Local checks before the deploy",
  "g0-predeploy": "Changes before the deploy",
} as const;
const UNPROVEN_HEADING = /^##\s+(what is not proven|not proven|still unproven)/i;

export interface Receipt {
  readonly file: string;
  readonly title: string;
  /** Rows of the receipt's tables whose status cell is `[E]` (evidenced by a run). */
  readonly proven: readonly string[];
  /** The bullets of its "not proven" section. */
  readonly unproven: readonly string[];
}

/** The text of a Markdown fragment: emphasis, code marks and link targets removed. */
const plain = (text: string): string =>
  text.replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/\*\*|`/g, "");

/** A fragment as a sentence. One that opens on a code name keeps its case. */
const sentence = (text: string): string =>
  text.startsWith("`") ? plain(text) : plain(text.charAt(0).toUpperCase() + text.slice(1));

export function unprovenItems(lines: readonly string[]): string[] {
  const start = lines.findIndex((line) => UNPROVEN_HEADING.test(line));
  if (start < 0) {
    return [];
  }
  const items: string[] = [];
  for (const line of lines.slice(start + 1)) {
    if (line.startsWith("## ")) {
      break;
    }
    const bullet = /^(?:- |\d+\. )(.*)$/.exec(line);
    if (bullet?.[1] !== undefined) {
      items.push(bullet[1]);
    } else if (line.startsWith("  ") && items.length > 0) {
      const nested = /^\s+- (.*)$/.exec(line)?.[1];
      const rest = nested === undefined ? ` ${line.trim()}` : ` · ${nested}`;
      items.push(`${items.pop() ?? ""}${rest}`);
    }
  }
  return items.map(sentence);
}

/** A claim carries `[E]` on a table row, a heading or a bullet; code names in brackets are dropped. */
export function provenRows(lines: readonly string[]): string[] {
  return lines.flatMap((line) => {
    if (line.startsWith("|")) {
      const [, first, ...rest] = line.split("|").map((cell) => cell.trim());
      const status = rest.findLast((cell) => cell !== "");
      return first !== undefined && status?.startsWith("[E]") ? [sentence(first)] : [];
    }
    const marked =
      /^#{2,6}\s+(.*?)\s*\[E\]\s*$/.exec(line)?.[1] ??
      /^\s*(?:[-*]|\d+\.)\s+(.*\[E\].*)$/.exec(line)?.[1]?.replace(/\s*\[E\]\s*/g, " ");
    const text = marked?.replace(/\s*\([^)]*`[^)]*\)/g, "").trim();
    return text === undefined || text === "" ? [] : [sentence(text)];
  });
}

/** The receipts of `docs/`, read at request time: the page shows what the repository says today. */
export async function readReceipts(): Promise<Receipt[]> {
  const docs = path.join(process.cwd(), "..", "docs");
  return Promise.all(
    Object.entries(RECEIPTS).map(async ([name, title]) => {
      const lines = (await readFile(path.join(docs, `${name}.md`), "utf8")).split("\n");
      return {
        file: `docs/${name}.md`,
        title,
        proven: provenRows(lines),
        unproven: unprovenItems(lines),
      };
    }),
  );
}

/** The receipt a link points to: a launch transaction (`docs/receipts/`) or a document (`docs/`). Null if unknown. */
export async function readReceiptText(name: string): Promise<string | null> {
  if (!/^[A-Za-z0-9._-]+$/.test(name)) return null;
  const docs = path.join(process.cwd(), "..", "docs");
  for (const file of [path.join(docs, "receipts", `${name}.json`), path.join(docs, `${name}.md`)]) {
    try {
      return await readFile(file, "utf8");
    } catch {
      // not this one: try the next place
    }
  }
  return null;
}
