/** The Phoenix API client and the RPC client, over a fake transport. */

import { describe, expect, it } from "vitest";

import {
  BUILD_REGISTER_PATH,
  MAINNET_GENESIS_HASH,
  SEND_REGISTER_PATH,
  SPL_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../src/constants.ts";
import { HttpError, ResponseShapeError, RpcError, WrongClusterError } from "../src/errors.ts";
import type { FetchLike } from "../src/http.ts";
import { createSilentLogger } from "../src/logger.ts";
import { createPhoenixApi } from "../src/phoenix-api.ts";
import { assertMainnet, createSolanaRpc } from "../src/rpc.ts";
import { apiResponseFor, syntheticAddress } from "./helpers.ts";

const logger = createSilentLogger();
const noSleep = (): Promise<void> => Promise.resolve();
const parties = {
  feePayer: syntheticAddress(0x11),
  authority: syntheticAddress(0x21),
  traderAccount: syntheticAddress(0x31),
};

interface Seen {
  readonly url: string;
  readonly body: unknown;
}

function scripted(responses: readonly (() => Response | Error)[]): {
  fetch: FetchLike;
  seen: Seen[];
} {
  const seen: Seen[] = [];
  let index = 0;
  return {
    seen,
    fetch: (url, init) => {
      if (typeof init.body !== "string") {
        throw new Error("test transport: a string body is expected");
      }
      seen.push({ url, body: JSON.parse(init.body) as unknown });
      const next = responses[Math.min(index, responses.length - 1)];
      index += 1;
      const result = next === undefined ? new Error("no scripted response") : next();
      return result instanceof Error ? Promise.reject(result) : Promise.resolve(result);
    },
  };
}

describe("Phoenix API client", () => {
  const baseUrl = "https://perp-api.phoenix.trade";

  it("posts the build request with maxPositions 128 and parses the answer", async () => {
    const { fetch, seen } = scripted([() => Response.json(apiResponseFor(parties))]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    const response = await api.buildRegisterIxs({
      traderAuthority: parties.authority,
      txFeePayer: parties.feePayer,
    });
    expect(response).toEqual(apiResponseFor(parties));
    expect(seen).toEqual([
      {
        url: `${baseUrl}${BUILD_REGISTER_PATH}`,
        body: {
          traderAuthority: parties.authority,
          txFeePayer: parties.feePayer,
          maxPositions: 128,
        },
      },
    ]);
    expect(seen[0]?.url).toBe("https://perp-api.phoenix.trade/v1/exchange/build-register-ixs");
  });

  it("retries the build on 429 and then succeeds", async () => {
    const { fetch, seen } = scripted([
      () => new Response("slow down", { status: 429 }),
      () => new Response("oops", { status: 502 }),
      () => Response.json(apiResponseFor(parties)),
    ]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    await expect(
      api.buildRegisterIxs({ traderAuthority: parties.authority, txFeePayer: parties.feePayer }),
    ).resolves.toBeDefined();
    expect(seen).toHaveLength(3);
  });

  it("gives up after five rate-limited attempts", async () => {
    const { fetch, seen } = scripted([() => new Response("slow down", { status: 429 })]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    await expect(
      api.buildRegisterIxs({ traderAuthority: parties.authority, txFeePayer: parties.feePayer }),
    ).rejects.toMatchObject({ status: 429 });
    expect(seen).toHaveLength(5);
  });

  it("does not retry a 400 and keeps the body", async () => {
    const { fetch, seen } = scripted([
      () => new Response('{"error":"invalid trader authority"}', { status: 400 }),
    ]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    let thrown: unknown;
    try {
      await api.buildRegisterIxs({
        traderAuthority: parties.authority,
        txFeePayer: parties.feePayer,
      });
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(HttpError);
    expect((thrown as HttpError).bodySnippet).toContain("invalid trader authority");
    expect(seen).toHaveLength(1);
  });

  it("refuses a build answer with an unknown field", async () => {
    const { fetch } = scripted([
      () => Response.json({ ...apiResponseFor(parties), lookupTables: [] }),
    ]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    await expect(
      api.buildRegisterIxs({ traderAuthority: parties.authority, txFeePayer: parties.feePayer }),
    ).rejects.toBeInstanceOf(ResponseShapeError);
  });

  const sendRequest = {
    traderAuthority: parties.authority,
    txFeePayer: parties.feePayer,
    transaction: "AQID",
  };
  const sendAnswer = {
    signature:
      "5cdub4yUAPi1KGoc4dFA4v6UpJB9HE6kG6h5zmLFM9M6KQdfqFzZctAieYRyJLzjjWH6uFYR7ht3w8EEmPVFceZv",
    traderPda: parties.traderAccount,
    traderOnboarder: syntheticAddress(0x41),
    txFeePayer: parties.feePayer,
    maxPositions: 128,
    includeRegisterTrader: true,
    somethingNew: "kept",
  };

  it("posts the send request with the indexes the docs show", async () => {
    const { fetch, seen } = scripted([() => Response.json(sendAnswer)]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    const response = await api.sendRegisterIxs(sendRequest, () => Promise.resolve(false));
    expect(response).toEqual(sendAnswer);
    expect(seen).toEqual([
      {
        url: `${baseUrl}${SEND_REGISTER_PATH}`,
        body: {
          transaction: "AQID",
          traderAuthority: parties.authority,
          txFeePayer: parties.feePayer,
          maxPositions: 128,
          traderPdaIndex: 0,
          traderSubaccountIndex: 0,
        },
      },
    ]);
    expect(seen[0]?.url).toBe("https://perp-api.phoenix.trade/v1/exchange/send-register-ixs");
  });

  it("stops retrying the send once the transaction is on chain", async () => {
    const { fetch, seen } = scripted([() => new TypeError("socket hang up")]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    let checks = 0;
    const response = await api.sendRegisterIxs(sendRequest, () => {
      checks += 1;
      return Promise.resolve(checks >= 2);
    });
    expect(response).toBe("landed-without-response");
    expect(seen).toHaveLength(2);
  });

  it("does not retry a refused send", async () => {
    const { fetch, seen } = scripted([
      () => new Response("authority not allowed", { status: 403 }),
    ]);
    const api = createPhoenixApi({ baseUrl, logger, fetch, sleep: noSleep });
    await expect(
      api.sendRegisterIxs(sendRequest, () => Promise.resolve(false)),
    ).rejects.toMatchObject({ status: 403, bodySnippet: "authority not allowed" });
    expect(seen).toHaveLength(1);
  });
});

describe("Solana RPC client", () => {
  const result = (value: unknown) => (): Response =>
    Response.json({ jsonrpc: "2.0", id: 1, result: value });

  it("sends JSON-RPC 2.0 and never a sendTransaction", async () => {
    const { fetch, seen } = scripted([result(MAINNET_GENESIS_HASH)]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    await assertMainnet(rpc);
    expect(seen[0]?.body).toMatchObject({ jsonrpc: "2.0", method: "getGenesisHash", params: [] });
    expect(Object.keys(rpc)).not.toContain("sendTransaction");
    expect(Object.keys(rpc).sort()).toEqual(
      [
        "getAccount",
        "getBlockHeight",
        "getGenesisHash",
        "getLatestBlockhash",
        "getMinimumBalanceForRentExemption",
        "getMultipleAccounts",
        "getSignatureStatus",
        "getTokenAccountsByOwner",
        "getTransaction",
        "simulateTransaction",
      ].sort(),
    );
  });

  it("refuses a cluster that is not mainnet-beta", async () => {
    const devnet = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
    const { fetch } = scripted([result(devnet)]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    await expect(assertMainnet(rpc)).rejects.toBeInstanceOf(WrongClusterError);
  });

  it("decodes an account and a missing account", async () => {
    const account = {
      lamports: 178_137_230,
      owner: SYSTEM_PROGRAM_ID,
      data: ["AQID", "base64"],
      executable: false,
      rentEpoch: 18446744073709552000,
      space: 3,
    };
    const { fetch } = scripted([
      result({ context: { slot: 7 }, value: account }),
      result({ context: { slot: 8 }, value: null }),
    ]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    expect(await rpc.getAccount(parties.feePayer, "confirmed")).toEqual({
      slot: 7,
      account: {
        lamports: 178_137_230n,
        owner: SYSTEM_PROGRAM_ID,
        data: Uint8Array.of(1, 2, 3),
        executable: false,
      },
    });
    expect(await rpc.getAccount(parties.feePayer, "confirmed")).toEqual({ slot: 8, account: null });
  });

  it("turns a JSON-RPC error into RpcError without retrying", async () => {
    const { fetch, seen } = scripted([
      () =>
        Response.json({
          jsonrpc: "2.0",
          id: 1,
          error: { code: -32602, message: "Invalid params" },
        }),
    ]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    let thrown: unknown;
    try {
      await rpc.getMinimumBalanceForRentExemption(5360);
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(RpcError);
    expect((thrown as RpcError).code).toBe(-32602);
    expect(seen).toHaveLength(1);
  });

  it("retries HTTP 429 from the RPC and then answers", async () => {
    const { fetch, seen } = scripted([
      () => new Response("Too Many Requests", { status: 429 }),
      result(27_879_040),
    ]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    expect(await rpc.getMinimumBalanceForRentExemption(5360)).toBe(27_879_040n);
    expect(seen).toHaveLength(2);
  });

  it("refuses a result of the wrong shape", async () => {
    const { fetch } = scripted([result({ context: { slot: 1 }, value: { blockhash: 12 } })]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    await expect(rpc.getLatestBlockhash("finalized")).rejects.toBeInstanceOf(ResponseShapeError);
  });

  it("refuses a getMultipleAccounts answer of the wrong length", async () => {
    const { fetch } = scripted([result({ context: { slot: 1 }, value: [null] })]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    await expect(
      rpc.getMultipleAccounts([parties.feePayer, parties.authority], "confirmed"),
    ).rejects.toBeInstanceOf(ResponseShapeError);
  });

  it("reads a signature status, a pending one and a failed one", async () => {
    const { fetch } = scripted([
      result({ context: { slot: 1 }, value: [null] }),
      result({
        context: { slot: 2 },
        value: [{ slot: 2, confirmations: 3, err: null, confirmationStatus: "confirmed" }],
      }),
      result({
        context: { slot: 3 },
        value: [
          {
            slot: 3,
            confirmations: null,
            err: { InstructionError: [0, "Custom"] },
            confirmationStatus: "finalized",
          },
        ],
      }),
    ]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    expect(await rpc.getSignatureStatus("sig")).toBeNull();
    expect(await rpc.getSignatureStatus("sig")).toEqual({
      slot: 2,
      err: null,
      confirmationStatus: "confirmed",
    });
    expect((await rpc.getSignatureStatus("sig"))?.err).toEqual({ InstructionError: [0, "Custom"] });
  });

  it("lists token accounts by owner for one token program", async () => {
    const { fetch, seen } = scripted([
      result({
        context: { slot: 1 },
        value: [
          { pubkey: syntheticAddress(0x51), account: {} },
          { pubkey: syntheticAddress(0x52), account: {} },
        ],
      }),
    ]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    expect(await rpc.getTokenAccountsByOwner(parties.feePayer, SPL_TOKEN_PROGRAM_ID)).toEqual([
      syntheticAddress(0x51),
      syntheticAddress(0x52),
    ]);
    expect(seen[0]?.body).toMatchObject({
      method: "getTokenAccountsByOwner",
      params: [parties.feePayer, { programId: SPL_TOKEN_PROGRAM_ID }, { encoding: "base64" }],
    });
  });

  it("asks the simulation for no signature verification and the two accounts", async () => {
    const { fetch, seen } = scripted([
      result({
        context: { slot: 9 },
        value: { err: null, logs: [], accounts: [null, null], unitsConsumed: 1 },
      }),
    ]);
    const rpc = createSolanaRpc({ url: "https://rpc.invalid", logger, fetch, sleep: noSleep });
    const simulation = await rpc.simulateTransaction("AQID", [
      parties.feePayer,
      parties.traderAccount,
    ]);
    expect(simulation.fee).toBeUndefined();
    expect(simulation.preBalances).toBeUndefined();
    expect(seen[0]?.body).toMatchObject({
      method: "simulateTransaction",
      params: [
        "AQID",
        {
          sigVerify: false,
          replaceRecentBlockhash: true,
          accounts: { encoding: "base64", addresses: [parties.feePayer, parties.traderAccount] },
        },
      ],
    });
  });
});
