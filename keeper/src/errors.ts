/** An error as a log field: name and message only, with every secret (the RPC URL) masked. */
export function describeError(
  error: unknown,
  secrets: readonly string[],
): { name: string; message: string } {
  const name = error instanceof Error ? error.name : "NonError";
  let message = error instanceof Error ? error.message : String(error);
  for (const secret of secrets) {
    message = message.replaceAll(secret, "[redacted]");
  }
  return { name, message };
}
