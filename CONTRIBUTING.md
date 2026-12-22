# Contributing

Ideas, bug reports and pull requests are welcome. For something larger, please open an issue first.

## Set up

You need Rust 1.90 or newer, CMake, a C compiler and Node.js 24 or newer.

```sh
cd server && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check
cd ../clients && npm ci && npm run check && npm test && npm run build
```

`npm run build` writes `clients/dist/opencode.js`. The server hands out this file, so it belongs in the commit.

With real OpenCode programs and a scripted model:

```sh
npm install -g @opencode/cli@2.6.6
cd server && cargo build && cd ..
node --test tests/e2e/opencode.test.mjs
```

## Good to know

- `server/src/swarm.rs` holds the rules. A change there needs a test in `server/tests/swarm.rs`.
- The wording in `shared/guide.md` and in the search question was found by testing. Small changes can have large effects, so say how you tested yours.
- Your test tool is not recognised? A sample of its real output in `clients/test/fixtures` is a great contribution. Remove private data first.

## Releases

A pull request with one of these labels makes a release when it is merged into `main`:

| Label | Version | For |
|---|---|---|
| `release:patch` | 0.1.0 → 0.1.1 | Fixes |
| `release:minor` | 0.1.1 → 0.2.0 | New features |
| `release:major` | 0.2.0 → 1.0.0 | Changes that need work from the users |

Without a label nothing is released. Do not change version numbers by hand.
