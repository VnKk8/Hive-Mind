// Sets the version everywhere it is written. Usage: node scripts/version.mjs <patch|minor|major|1.2.3>
import { readFileSync, writeFileSync } from "node:fs"

const at = (file) => new URL(`../${file}`, import.meta.url)
const read = (file) => readFileSync(at(file), "utf8")
const old = JSON.parse(read("clients/package.json")).version
const wanted = process.argv[2] ?? ""
const [major, minor, patch] = old.split(".").map(Number)
const next = { major: `${major + 1}.0.0`, minor: `${major}.${minor + 1}.0`, patch: `${major}.${minor}.${patch + 1}` }[wanted] ?? wanted.replace(/^v/, "")
if (!/^\d+\.\d+\.\d+$/.test(next)) throw new Error(`Not a version: "${wanted}". Use patch, minor, major or a version such as 1.2.3.`)

/** Every pattern must fit exactly `times` times, so that no file is forgotten when its format changes. */
function replace(file, pattern, text, times = 1) {
  const before = read(file)
  const found = before.match(new RegExp(pattern, "gm"))?.length ?? 0
  if (found !== times) throw new Error(`${file}: expected ${times} places for the version, found ${found}`)
  writeFileSync(at(file), before.replace(new RegExp(pattern, "gm"), text))
}
const v = old.replaceAll(".", "\\.")
replace("server/Cargo.toml", `^version = "${v}"$`, `version = "${next}"`)
replace("server/Cargo.lock", `(name = "hive-server"\\nversion = ")${v}"`, `$1${next}"`)
replace("clients/package.json", `^  "version": "${v}"`, `  "version": "${next}"`)
replace("clients/package-lock.json", `("name": "hive-clients",\\n\\s+"version": ")${v}"`, `$1${next}"`, 2)
replace("clients/dist/opencode.js", `^// Hive ${v} `, `// Hive ${next} `)
console.log(next)
