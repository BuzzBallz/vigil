/** What the app's own `/api/rpc` forwards to the cluster: the reads and the simulation the app makes. */
const RELAYED_METHODS: ReadonlySet<string> = new Set([
  "getAccountInfo",
  "getMultipleAccounts",
  "getLatestBlockhash",
  "getBalance",
  "getSignatureStatuses",
  "simulateTransaction",
]);

/** The public endpoint answers 403 to a browser; the server may call it, or a provider's URL. */
export const upstreamRpcUrl = (): string =>
  process.env.RPC_URL ?? "https://api.mainnet-beta.solana.com";

export function isRelayable(body: unknown): boolean {
  if (typeof body !== "object" || body === null || Array.isArray(body)) {
    return false;
  }
  const { method } = body as { method?: unknown };
  return typeof method === "string" && RELAYED_METHODS.has(method);
}
