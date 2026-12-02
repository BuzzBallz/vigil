import type { NextConfig } from "next";

// @vigil/client imports files of scripts/g0-mainnet: the build root is the repository.
const root = new URL("..", import.meta.url).pathname;

const config: NextConfig = {
  transpilePackages: ["@vigil/client"],
  outputFileTracingRoot: root,
  turbopack: { root },
};

export default config;
