import {
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  getBase64Decoder,
  getBase64EncodedWireTransaction,
  createTransactionMessage,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Base64EncodedBytes, Instruction, Rpc, SolanaRpcApi } from "@solana/kit";
import { ACCOUNT_DISCRIMINATORS, MARGIN_ACCOUNT_LEN, PROGRAM_ID } from "@vigil/client";

export const programId = address(PROGRAM_ID);

/** Every margin account of the program: v5 layout only, anything else is not returned. */
export async function fetchMarginAccountData(
  rpc: Rpc<SolanaRpcApi>,
): Promise<{ pubkey: Address; data: Buffer }[]> {
  const accounts = await rpc
    .getProgramAccounts(programId, {
      encoding: "base64",
      filters: [
        { dataSize: BigInt(MARGIN_ACCOUNT_LEN) },
        {
          memcmp: {
            offset: 0n,
            bytes: getBase64Decoder().decode(
              ACCOUNT_DISCRIMINATORS.MarginAccount,
            ) as Base64EncodedBytes,
            encoding: "base64",
          },
        },
      ],
    })
    .send();
  return accounts.map((entry) => ({
    pubkey: entry.pubkey,
    data: Buffer.from(entry.account.data[0], "base64"),
  }));
}

/** `InstructionError: [index, { Custom: code }]` → code. */
export function customCode(err: unknown): number | null {
  if (typeof err !== "object" || err === null || !("InstructionError" in err)) {
    return null;
  }
  const detail = (err.InstructionError as unknown[])[1];
  if (typeof detail === "object" && detail !== null && "Custom" in detail) {
    return Number(detail.Custom);
  }
  return null;
}

/** Simulates one transaction signed by nobody; the fee payer is `caller`. */
export async function simulate(
  rpc: Rpc<SolanaRpcApi>,
  caller: Address,
  blockhash: Parameters<typeof setTransactionMessageLifetimeUsingBlockhash>[0],
  instructions: readonly Instruction[],
): Promise<{ ok: boolean; code: number | null; unitsConsumed: bigint | undefined }> {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(caller, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  const { value } = await rpc
    .simulateTransaction(getBase64EncodedWireTransaction(compileTransaction(message)), {
      encoding: "base64",
      sigVerify: false,
      replaceRecentBlockhash: true,
    })
    .send();
  return {
    ok: value.err === null,
    code: customCode(value.err),
    unitsConsumed: value.unitsConsumed,
  };
}
