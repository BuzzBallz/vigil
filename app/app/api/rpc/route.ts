import { isRelayable, upstreamRpcUrl } from "../../../lib/rpc-relay.ts";

export const dynamic = "force-dynamic";

const MAX_BODY_BYTES = 20_000;

const reply = (status: number, body: string): Response =>
  new Response(body, { status, headers: { "content-type": "application/json" } });

export async function POST(request: Request): Promise<Response> {
  const origin = request.headers.get("origin");
  if (origin !== null && new URL(origin).host !== request.headers.get("host")) {
    return reply(403, '{"error":"cross-origin"}');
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
  const upstream = await fetch(upstreamRpcUrl(), {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: text,
  });
  return reply(upstream.status, await upstream.text());
}
