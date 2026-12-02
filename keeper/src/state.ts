import { readFile, rename, writeFile } from "node:fs/promises";

/** What survives a restart: when the keeper last ran and what it last decided. */
export interface KeeperState {
  readonly lastTickS: number;
  readonly lastAccrualSimulatedS: number | null;
}

export async function readState(file: string): Promise<KeeperState | null> {
  try {
    return JSON.parse(await readFile(file, "utf8")) as KeeperState;
  } catch (error: unknown) {
    if (error instanceof Error && "code" in error && error.code === "ENOENT") {
      return null;
    }
    throw error;
  }
}

/** Written through a temporary file so a crash never leaves half a state. */
export async function writeState(file: string, state: KeeperState): Promise<void> {
  const temporary = `${file}.tmp`;
  await writeFile(temporary, JSON.stringify(state));
  await rename(temporary, file);
}
