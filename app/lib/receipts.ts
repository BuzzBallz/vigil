import { readFile } from "node:fs/promises";
import path from "node:path";

const RECEIPTS = ["collateral-side", "valuation", "pool", "g0-local", "g0-predeploy"] as const;
const UNPROVEN_HEADING = /^##\s+(what is not proven|not proven|still unproven)/i;

export interface Receipt {
  readonly file: string;
  readonly title: string;
  /** Rows of the receipt's tables whose status cell is `[E]` (evidenced by a run). */
  readonly proven: readonly string[];
  /** The bullets of its "not proven" section. */
  readonly unproven: readonly string[];
}

function unprovenItems(lines: readonly string[]): string[] {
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
      items.push(`${items.pop() ?? ""} ${line.trim()}`);
    }
  }
  return items;
}

function provenRows(lines: readonly string[]): string[] {
  return lines.flatMap((line) => {
    const cells = line.split("|").map((cell) => cell.trim());
    const [, first, ...rest] = cells;
    const status = rest.findLast((cell) => cell !== "");
    return line.startsWith("|") && first !== undefined && status?.startsWith("[E]")
      ? [first.replaceAll("`", "")]
      : [];
  });
}

/** The receipts of `docs/`, read at request time: the page shows what the repository says today. */
export async function readReceipts(): Promise<Receipt[]> {
  const docs = path.join(process.cwd(), "..", "docs");
  return Promise.all(
    RECEIPTS.map(async (name) => {
      const lines = (await readFile(path.join(docs, `${name}.md`), "utf8")).split("\n");
      const title = (lines[0] ?? "").replace(/^#\s*/, "");
      return {
        file: `docs/${name}.md`,
        title,
        proven: provenRows(lines),
        unproven: unprovenItems(lines),
      };
    }),
  );
}
