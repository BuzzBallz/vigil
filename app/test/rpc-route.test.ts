import assert from "node:assert/strict";
import { test } from "node:test";

import { POST } from "../app/api/rpc/route.ts";

const request = (body: string, address: string): Request =>
  new Request("http://localhost/api/rpc", {
    method: "POST",
    headers: { origin: "http://localhost", host: "localhost", "x-real-ip": address },
    body,
  });

/** Runs `call` with the cluster replaced by `upstream`, and returns the bodies it was sent. */
async function withUpstream(
  upstream: () => Promise<Response>,
  call: () => Promise<void>,
): Promise<string[]> {
  const sent: string[] = [];
  const original = globalThis.fetch;
  globalThis.fetch = (_url, init) => {
    sent.push(typeof init?.body === "string" ? init.body : "not a string");
    return upstream();
  };
  try {
    await call();
  } finally {
    globalThis.fetch = original;
  }
  return sent;
}

void test("forwards the request it checked, not the text it received", async () => {
  const sent = await withUpstream(
    () => Promise.resolve(new Response('{"jsonrpc":"2.0","id":1,"result":0}')),
    async () => {
      const twice =
        '{"jsonrpc":"2.0","id":1,"method":"sendTransaction","params":["AA"],"method":"getBalance"}';
      const response = await POST(request(twice, "203.0.113.7"));
      assert.equal(response.status, 200);
    },
  );
  assert.deepEqual(
    sent.map((body) => JSON.parse(body) as unknown),
    [{ jsonrpc: "2.0", id: 1, method: "getBalance", params: ["AA"] }],
  );
  assert.equal(sent.join("").includes("sendTransaction"), false);
});

void test("a method that is not relayed never reaches the cluster", async () => {
  const sent = await withUpstream(
    () => Promise.resolve(new Response("{}")),
    async () => {
      const response = await POST(
        request(
          '{"jsonrpc":"2.0","id":1,"method":"sendTransaction","params":["AA"]}',
          "203.0.113.8",
        ),
      );
      assert.equal(response.status, 400);
    },
  );
  assert.deepEqual(sent, []);
});

void test("an upstream that does not answer gives 502 and no detail", async () => {
  await withUpstream(
    () => Promise.reject(new Error("connect failed: https://rpc.example/?api-key=secret")),
    async () => {
      const response = await POST(
        request('{"jsonrpc":"2.0","id":1,"method":"getBalance","params":["AA"]}', "203.0.113.9"),
      );
      assert.equal(response.status, 502);
      assert.equal(await response.text(), '{"error":"upstream unavailable"}');
    },
  );
});
