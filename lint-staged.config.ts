import type { Configuration } from "lint-staged";

const config: Configuration = {
  "**/*.{ts,tsx,js,jsx,json,jsonc,css}": [
    "biome check --write --no-errors-on-unmatched",
  ],
  "src-tauri/**/*.{rs,toml,lock}": () => {
    return "cargo fmt --manifest-path src-tauri/Cargo.toml --all --check";
  },
};

export default config;
