declare namespace NodeJS {
  interface ProcessEnv {
    /** Solana RPC the app reads the accounts from. */
    NEXT_PUBLIC_RPC_URL?: string;
  }
}
