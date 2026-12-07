import {
  clientAddress,
  isRelayable,
  isSameOrigin,
  upstreamRpcUrl,
  withinRate,
} from "../../../lib/rpc-relay.ts";

export const dynamic = "force-dynamic";

const MAX_BODY_BYTES = 20_000;
const UPSTREAM_TIMEOUT_MS = 15_000;

const reply = (status: number, body: string): Response =>
  new Response(body, { status, headers: { "content-type": "application/json" } });

export async function POST(request: Request): Promise<Response> {
  if (!isSameOrigin(request.headers.get("origin"), request.headers.get("host"))) {
    return reply(403, '{"error":"cross-origin"}');
  }
  if (!withinRate(clientAddress(request.headers), Date.now())) {
    return reply(429, '{"error":"too many requests"}');
  }
  const text = await request.text();
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return reply(400, '{"error":"not json"}');
  }
  if (text.length > MAX_BODY_BYTES || !isRelayable(body)) {
    return reply(400, '{"error":"method not relayed"}');
  }
  try {
    const upstream = await fetch(upstreamRpcUrl(), {
      method: "POST",
      headers: { "content-type": "application/json" },
      // Rebuilt from the object that was checked, never the text received: a body may name
      // "method" twice, the check reads the last one, and a server may run the first.
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(UPSTREAM_TIMEOUT_MS),
    });
    return reply(upstream.status, await upstream.text());
  } catch {
    // The cause can carry the upstream URL, which may hold a provider key: it is not sent back.
    return reply(502, '{"error":"upstream unavailable"}');
  }
}
