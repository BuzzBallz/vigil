import { readFile } from "node:fs/promises";
import path from "node:path";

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
