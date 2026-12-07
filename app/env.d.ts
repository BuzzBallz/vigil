declare namespace NodeJS {
  interface ProcessEnv {
    /** Solana RPC the server relays the browser's reads to (default: the public endpoint). */
    RPC_URL?: string;
  }
}
