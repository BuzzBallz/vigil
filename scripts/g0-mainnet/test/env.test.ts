import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { ENV_KEYS, expandHome, parseEnvFor, readEnvSource, REQUIRED_KEYS } from "../src/env.ts";
import { ConfigError } from "../src/errors.ts";

const valid = {
  SOLANA_RPC_URL: "https://api.mainnet-beta.solana.com",
  PHOENIX_API_BASE_URL: "https://perp-api.phoenix.trade",
  VIGIL_PROGRAM_ID: "BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY",
  VIGIL_OWNER_PUBKEY: "8qbHbw2BbbTHBW1sbeqakYXVKRQM8Ne7pLK7m6CVfeR",
  WALLET_KEYPAIR_PATH: "~/.config/solana/vigil/g0-wallet-keypair.json",
  APP_LOG_LEVEL: "info",
};

function messageOf(run: () => unknown): string {
  try {
    run();
  } catch (error: unknown) {
    expect(error).toBeInstanceOf(ConfigError);
    return (error as Error).message;
  }
  throw new Error("expected a ConfigError");
}

describe(".env.example", () => {
  const example = readFileSync(fileURLToPath(new URL("../.env.example", import.meta.url)), "utf8");
  const assignments = example
    .split("\n")
    .filter((line) => line.trim() !== "" && !line.trim().startsWith("#"));

  it("lists every key, once, and only those", () => {
    expect(assignments.map((line) => line.split("=")[0])).toEqual([...ENV_KEYS]);
  });

  it("holds no value", () => {
    for (const line of assignments) {
      expect(line).toMatch(/^[A-Z_]+=$/);
    }
  });

  it("stops every command with the list of what is missing when used as is", () => {
    const source: Record<string, string> = {};
    for (const line of assignments) {
      source[line.split("=")[0] ?? ""] = "";
    }
    expect(messageOf(() => parseEnvFor("register-send", source))).toContain(
      "missing environment variables: SOLANA_RPC_URL, PHOENIX_API_BASE_URL, VIGIL_PROGRAM_ID, VIGIL_OWNER_PUBKEY, WALLET_KEYPAIR_PATH, APP_LOG_LEVEL",
    );
  });
});

describe("parseEnvFor", () => {
  it("accepts a complete environment for the send command", () => {
    const env = parseEnvFor("register-send", valid);
    expect(env.SOLANA_RPC_URL).toBe(valid.SOLANA_RPC_URL);
    expect(env.PHOENIX_API_BASE_URL).toBe("https://perp-api.phoenix.trade");
    expect(env.VIGIL_PROGRAM_ID).toBe(valid.VIGIL_PROGRAM_ID);
    expect(env.VIGIL_OWNER_PUBKEY).toBe(valid.VIGIL_OWNER_PUBKEY);
    expect(env.WALLET_KEYPAIR_PATH).toBe(
      join(homedir(), ".config/solana/vigil/g0-wallet-keypair.json"),
    );
    expect(env.APP_LOG_LEVEL).toBe("info");
  });

  it("names every missing variable at once", () => {
    const message = messageOf(() =>
      parseEnvFor("register", { APP_LOG_LEVEL: "info", VIGIL_PROGRAM_ID: "   " }),
    );
    expect(message).toContain(
      "missing environment variables: SOLANA_RPC_URL, PHOENIX_API_BASE_URL, VIGIL_PROGRAM_ID, VIGIL_OWNER_PUBKEY",
    );
    expect(message).not.toContain("APP_LOG_LEVEL");
    expect(message).not.toContain("WALLET_KEYPAIR_PATH");
  });

  it("needs the keypair path only to send", () => {
    const withoutKeypair: Record<string, string> = { ...valid };
    delete withoutKeypair["WALLET_KEYPAIR_PATH"];
    expect(() => parseEnvFor("derive", withoutKeypair)).not.toThrow();
    expect(() => parseEnvFor("status", withoutKeypair)).not.toThrow();
    expect(() => parseEnvFor("register", withoutKeypair)).not.toThrow();
    expect(messageOf(() => parseEnvFor("register-send", withoutKeypair))).toContain(
      "missing environment variables: WALLET_KEYPAIR_PATH",
    );
    expect(REQUIRED_KEYS.derive).not.toContain("SOLANA_RPC_URL");
    expect(REQUIRED_KEYS.status).not.toContain("PHOENIX_API_BASE_URL");
  });

  it("does not validate what the command does not use", () => {
    expect(() =>
      parseEnvFor("derive", {
        ...valid,
        SOLANA_RPC_URL: "not a url",
        WALLET_KEYPAIR_PATH: "relative",
      }),
    ).not.toThrow();
  });

  it.each([
    ["SOLANA_RPC_URL", "http://api.mainnet-beta.solana.com", "https://"],
    ["SOLANA_RPC_URL", "https://user:pass@rpc.example", "credentials"],
    ["SOLANA_RPC_URL", "api.mainnet-beta.solana.com", "https://"],
    ["PHOENIX_API_BASE_URL", "https://perp-api.phoenix.trade/v1", "bare origin"],
    ["PHOENIX_API_BASE_URL", "https://perp-api.phoenix.trade/?a=1", "bare origin"],
    ["VIGIL_PROGRAM_ID", "not-base58-0OIl", "base58"],
    ["VIGIL_OWNER_PUBKEY", "abc", "base58"],
    ["WALLET_KEYPAIR_PATH", "keys/wallet.json", "absolute"],
    ["APP_LOG_LEVEL", "verbose", "one of debug, info, warn, error"],
  ])("refuses %s=%s", (key, value, fragment) => {
    const message = messageOf(() => parseEnvFor("register-send", { ...valid, [key]: value }));
    expect(message).toContain("invalid environment variables");
    expect(message).toContain(key);
    expect(message).toContain(fragment);
  });

  it("keeps an API key in the RPC URL out of the error message", () => {
    const message = messageOf(() =>
      parseEnvFor("status", { ...valid, SOLANA_RPC_URL: "http://rpc.example/?api-key=SECRET" }),
    );
    expect(message).not.toContain("SECRET");
  });

  it("normalises the API base URL to its origin", () => {
    expect(
      parseEnvFor("register", { ...valid, PHOENIX_API_BASE_URL: "https://perp-api.phoenix.trade/" })
        .PHOENIX_API_BASE_URL,
    ).toBe("https://perp-api.phoenix.trade");
  });
});

describe("expandHome", () => {
  it.each([
    ["~/a/b.json", join(homedir(), "a/b.json")],
    ["$HOME/a/b.json", join(homedir(), "a/b.json")],
    ["${HOME}/a/b.json", join(homedir(), "a/b.json")],
    ["/abs/b.json", "/abs/b.json"],
    ["relative/b.json", "relative/b.json"],
    ["~other/b.json", "~other/b.json"],
  ])("%s", (input, expected) => {
    expect(expandHome(input)).toBe(expected);
  });
});

describe("readEnvSource", () => {
  const directory = mkdtempSync(join(tmpdir(), "g0-env-test-"));
  const file = join(directory, "fixture.env");
  writeFileSync(
    file,
    [
      "# comment",
      "APP_LOG_LEVEL=debug",
      "SOLANA_RPC_URL=https://from-file.example",
      "UNRELATED_SECRET=should-not-be-read",
      "",
    ].join("\n"),
  );

  it("reads the six keys from the file and nothing else", () => {
    const source = readEnvSource(file, {});
    expect(Object.keys(source).sort()).toEqual([...ENV_KEYS].sort());
    expect(source["APP_LOG_LEVEL"]).toBe("debug");
    expect(source["SOLANA_RPC_URL"]).toBe("https://from-file.example");
    expect(source["VIGIL_PROGRAM_ID"]).toBeUndefined();
    expect(JSON.stringify(source)).not.toContain("should-not-be-read");
  });

  it("lets the process environment win, unless it is empty", () => {
    const source = readEnvSource(file, { APP_LOG_LEVEL: "error", SOLANA_RPC_URL: "" });
    expect(source["APP_LOG_LEVEL"]).toBe("error");
    expect(source["SOLANA_RPC_URL"]).toBe("https://from-file.example");
  });

  it("works without a file", () => {
    const source = readEnvSource(join(directory, "missing.env"), { APP_LOG_LEVEL: "warn" });
    expect(source["APP_LOG_LEVEL"]).toBe("warn");
    expect(source["SOLANA_RPC_URL"]).toBeUndefined();
  });
});
