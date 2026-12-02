const MIN_SECRET_LENGTH = 4;

/**
 * Every piece of an RPC URL that can carry a key, raw and decoded: the URL itself and its
 * normalised form, the credentials, the query values and the path segments. Shorter pieces are
 * skipped: masking "v1" would mangle every message.
 */
export function secretsOf(rpcUrl: string): string[] {
  const pieces = new Set<string>([rpcUrl]);
  try {
    const url = new URL(rpcUrl);
    pieces.add(url.href);
    pieces.add(url.username);
    pieces.add(url.password);
    for (const value of url.searchParams.values()) pieces.add(value);
    for (const segment of url.pathname.split("/")) pieces.add(segment);
  } catch {
    // Not a URL: the whole string is still masked.
  }
  for (const piece of [...pieces]) {
    try {
      pieces.add(decodeURIComponent(piece));
    } catch {
      // Not percent-encoded.
    }
  }
  // Longest first, so a piece is masked before the pieces inside it.
  return [...pieces]
    .filter((piece) => piece.length >= MIN_SECRET_LENGTH)
    .sort((a, b) => b.length - a.length);
}

/** An error as a log field: name and message only, with every secret masked. */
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
