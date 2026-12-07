import type { NextConfig } from "next";

// @vigil/client imports files of scripts/g0-mainnet: the build root is the repository.
const root = new URL("..", import.meta.url).pathname;

const config: NextConfig = {
  transpilePackages: ["@vigil/client"],
  outputFileTracingRoot: root,
  turbopack: { root },
  // The risk and judge pages read the receipts at request time: a serverless build must ship them.
  outputFileTracingIncludes: {
    "/risk": ["../docs/*.md"],
    "/judge": ["../docs/receipts/*.json"],
    "/receipts/[name]": ["../docs/*.md", "../docs/receipts/*.json"],
  },
};

export default config;
