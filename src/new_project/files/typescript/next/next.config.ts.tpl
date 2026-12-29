import type { NextConfig } from "next";

const config: NextConfig = {
  // Without it Next.js writes instructions for coding agents into the project.
  agentRules: false,
};

export default config;
