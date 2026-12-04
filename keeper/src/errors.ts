import { isSolanaError } from "@solana/kit";

/**
 * An error as a log field: its name and a code, never its message. A message can echo the RPC
 * URL (and the API key in it) in forms no list of patterns covers; the name and the code cannot.
 */
export function describeError(error: unknown): { name: string; code?: string | number } {
  if (!(error instanceof Error)) {
    return { name: "NonError" };
  }
  // @solana/kit keeps its numeric code in the context, next to fields that stay unlogged.
  const code: unknown = isSolanaError(error)
    ? error.context.__code
    : (error as { code?: unknown }).code;
  return typeof code === "string" || typeof code === "number"
    ? { name: error.name, code }
    : { name: error.name };
}
