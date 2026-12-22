// Makes one file out of the OpenCode plugin. The server hands it out, so a user needs no package manager.
import { build } from "esbuild"
import { readFileSync } from "node:fs"

const { version } = JSON.parse(readFileSync(new URL("package.json", import.meta.url), "utf8"))
await build({
  absWorkingDir: import.meta.dirname,
  entryPoints: { opencode: "opencode/index.ts" },
  outdir: process.argv[2] ?? "dist",
  bundle: true, format: "esm", platform: "node", target: "node22", charset: "utf8",
  loader: { ".md": "text" },
  legalComments: "none",
  banner: { js: `// Hive ${version} for OpenCode. MIT License. Built from clients/opencode; do not edit.` },
})
