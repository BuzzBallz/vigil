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

const MAX_KEYS = 100;

export function isRelayable(body: unknown): boolean {
  if (typeof body !== "object" || body === null || Array.isArray(body)) {
    return false;
  }
  const { method, params } = body as { method?: unknown; params?: unknown };
  if (typeof method !== "string" || !RELAYED_METHODS.has(method)) {
    return false;
  }
  // One request may not ask for more than a page of accounts or statuses.
  const first = Array.isArray(params) ? (params as unknown[])[0] : undefined;
  return !Array.isArray(first) || first.length <= MAX_KEYS;
}

/** The request comes from a page of this site: a browser always sends `Origin` on a POST. */
export function isSameOrigin(origin: string | null, host: string | null): boolean {
  if (origin === null || host === null) {
    return false;
  }
  try {
    return new URL(origin).host === host;
  } catch {
    return false;
  }
}

const WINDOW_MS = 60_000;
const MAX_PER_WINDOW = 120;
const seen = new Map<string, number[]>();

/** shortcut: counts per server instance, so a few instances allow a few times the limit; use a shared store if abuse shows. */
export function withinRate(client: string, now: number): boolean {
  const recent = (seen.get(client) ?? []).filter((at) => now - at < WINDOW_MS);
  if (recent.length >= MAX_PER_WINDOW) {
    seen.set(client, recent);
    return false;
  }
  seen.set(client, [...recent, now]);
  if (seen.size > 10_000) {
    seen.clear();
  }
  return true;
}
