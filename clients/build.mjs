// Makes one file out of every client. The server hands them out, so a user needs no package manager.
import { build } from "esbuild"
import { readFileSync } from "node:fs"

const { version } = JSON.parse(readFileSync(new URL("package.json", import.meta.url), "utf8"))
for (const [name, from, what] of [["opencode.js", "opencode", "OpenCode"], ["hive.mjs", "hooks", "Claude Code and Codex"]]) await build({
  absWorkingDir: import.meta.dirname,
  entryPoints: [`${from}/index.ts`],
  outfile: `${process.argv[2] ?? "dist"}/${name}`,
  bundle: true, format: "esm", platform: "node", target: "node22", charset: "utf8",
  loader: { ".md": "text" },
  legalComments: "none",
  banner: { js: `// Hive ${version} for ${what}, updates itself. MIT License. Built from clients/${from}; do not edit.` },
})
