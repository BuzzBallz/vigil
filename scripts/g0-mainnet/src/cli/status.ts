/**
 * `status`: both trader accounts as they are on chain now, decoded.
 *
 * Read-only: two RPC reads, no key, no Phoenix API call. This is the command
 * that checks a receipt independently of the run that wrote it.
 */

import { createHash } from "node:crypto";

import { formatSol } from "../bytes.ts";
import { loadEnv } from "../env.ts";
import { ConfigError } from "../errors.ts";
import { field, headerLines, writeStdout } from "../output.ts";
import { addressesOfRole, ROLES } from "../pda.ts";
import { assertMainnet, createSolanaRpc } from "../rpc.ts";
import type { Commitment } from "../rpc.ts";
import { traderHeaderToJson } from "../trader-header.ts";
import { inspectTraderAccount } from "../trader-state.ts";
import type { TraderAccountState } from "../trader-state.ts";
import { hostOf, parseCliArgs, runCli, startup } from "./common.ts";

const HELP = `Usage: pnpm run status [--json] [--commitment finalized|confirmed]

Reads the Phoenix trader accounts of the trade and hedge authorities from the
chain and prints them decoded. Read-only: no key, no transaction.
Exit code 0 when both are registered, activated and acceptable to
link_phoenix; 2 otherwise; 1 on error.`;

function stateToJson(state: TraderAccountState): Record<string, unknown> {
  switch (state.kind) {
    case "absent":
      return { state: "absent" };
    case "not-phoenix":
      return {
        state: "not-phoenix",
        owner: state.owner,
        lamports: state.lamports.toString(),
        dataLength: state.dataLength,
      };
    case "undecodable":
      return {
        state: "undecodable",
        lamports: state.lamports.toString(),
        dataLength: state.dataLength,
        reason: state.reason,
      };
    case "registered":
      return {
        state: "registered",
        activated: state.activated,
        acceptableToLinkPhoenix: state.problems.length === 0,
        problems: state.problems,
        lamports: state.lamports.toString(),
        dataLength: state.dataLength,
        header: traderHeaderToJson(state.header),
      };
  }
}

function parseCommitment(value: string): Commitment {
  if (value === "finalized" || value === "confirmed") {
    return value;
  }
  throw new ConfigError(`--commitment must be finalized or confirmed, not ${value}`);
}

async function main(): Promise<number> {
  const values = parseCliArgs({
    json: { type: "boolean", default: false },
    commitment: { type: "string", default: "finalized" },
    help: { type: "boolean", default: false },
  });
  if (values.help) {
    writeStdout(HELP);
    return 0;
  }
  const commitment = parseCommitment(values.commitment);
  const env = loadEnv("status");
  const { logger, derived } = await startup(env, "g0:status");
  const rpc = createSolanaRpc({ url: env.SOLANA_RPC_URL, logger });
  logger.info({ rpcHost: hostOf(env.SOLANA_RPC_URL), commitment }, "reading the trader accounts");
  await assertMainnet(rpc);

  const targets = ROLES.map((role) => ({ role, ...addressesOfRole(derived, role) }));
  const read = await rpc.getMultipleAccounts(
    targets.map((target) => target.trader.address),
    commitment,
  );
  const rows = targets.map((target, index) => {
    const account = read.accounts[index] ?? null;
    return {
      ...target,
      state: inspectTraderAccount(account, {
        address: target.trader.address,
        authority: target.authority.address,
      }),
      dataSha256: account === null ? null : createHash("sha256").update(account.data).digest("hex"),
    };
  });
  const allReady = rows.every(
    (row) => row.state.kind === "registered" && row.state.problems.length === 0,
  );

  if (values.json) {
    writeStdout(
      JSON.stringify(
        {
          cluster: "mainnet-beta",
          commitment,
          slot: read.slot,
          programId: derived.programId,
          owner: derived.owner,
          accounts: rows.map((row) => ({
            role: row.role,
            authority: row.authority.address,
            traderAccount: row.trader.address,
            dataSha256: row.dataSha256,
            ...stateToJson(row.state),
          })),
          bothReady: allReady,
        },
        null,
        2,
      ),
    );
    return allReady ? 0 : 2;
  }

  writeStdout(field("cluster", `mainnet-beta, ${commitment}, slot ${read.slot}`));
  writeStdout(field("Vigil program id", derived.programId));
  writeStdout(field("owner", derived.owner));
  for (const row of rows) {
    writeStdout("");
    writeStdout(`=== ${row.role} authority ===`);
    writeStdout(field("authority (PDA of our program)", row.authority.address));
    writeStdout(field("trader account (Phoenix PDA)", row.trader.address));
    const state = row.state;
    switch (state.kind) {
      case "absent":
        writeStdout(field("state", "ABSENT: no account at this address"));
        break;
      case "not-phoenix":
        writeStdout(field("state", "OCCUPIED, NOT A PHOENIX ACCOUNT"));
        writeStdout(field("owner program", state.owner, 2));
        writeStdout(field("balance", `${formatSol(state.lamports)} SOL`, 2));
        writeStdout(field("data length", `${state.dataLength} bytes`, 2));
        break;
      case "undecodable":
        writeStdout(field("state", "OWNED BY PHOENIX, NOT A TRADER ACCOUNT"));
        writeStdout(field("reason", state.reason, 2));
        break;
      case "registered":
        writeStdout(
          field(
            "state",
            state.problems.length === 0
              ? "REGISTERED AND ACTIVATED, acceptable to link_phoenix"
              : state.activated
                ? "REGISTERED AND ACTIVATED, but NOT acceptable to link_phoenix"
                : "REGISTERED, NOT ACTIVATED",
          ),
        );
        writeStdout(field("balance", `${formatSol(state.lamports)} SOL`, 2));
        writeStdout(field("data length", `${state.dataLength} bytes`, 2));
        writeStdout(field("data sha256", row.dataSha256 ?? "", 2));
        for (const line of headerLines(state.header)) {
          writeStdout(line);
        }
        for (const problem of state.problems) {
          writeStdout(field("problem", problem, 2));
        }
        break;
    }
  }
  writeStdout("");
  writeStdout(field("both ready for link_phoenix", allReady ? "yes" : "no"));
  return allReady ? 0 : 2;
}

runCli(main);
