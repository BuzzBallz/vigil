import { readFile } from "node:fs/promises";
import path from "node:path";

const RECEIPTS = [
  "collateral-side",
  "valuation",
  "pool",
  "health",
  "hedge",
  "recovery",
  "unwind",
  "operator",
  "g0-local",
  "g0-predeploy",
] as const;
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

export function provenRows(lines: readonly string[]): string[] {
  return lines.flatMap((line) => {
    const cells = line.split("|").map((cell) => cell.trim());
    const [, first, ...rest] = cells;
    const status = rest.findLast((cell) => cell !== "");
    return line.startsWith("|") && first !== undefined && status?.startsWith("[E]")
      ? [sentence(first)]
      : [];
  });
}

/** The receipts of `docs/`, read at request time: the page shows what the repository says today. */
export async function readReceipts(): Promise<Receipt[]> {
  const docs = path.join(process.cwd(), "..", "docs");
  return Promise.all(
    RECEIPTS.map(async (name) => {
      const lines = (await readFile(path.join(docs, `${name}.md`), "utf8")).split("\n");
      const title = sentence((lines[0] ?? "").replace(/^#\s*|\s+slice\b|:\s*receipt\b/gi, ""));
      return {
        file: `docs/${name}.md`,
        title,
        proven: provenRows(lines),
        unproven: unprovenItems(lines),
      };
    }),
  );
}
