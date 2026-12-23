# Contributing

Ideas and bug reports are welcome as an issue, from everybody. **Only contributors of this repository can open pull requests.** Would you like to become one? Say so in an issue.

Nobody pushes to `main`. Every change is a pull request, and it can be merged when all tests are green and the owner has approved it.

## Set up

You need Rust 1.90 or newer, CMake, a C compiler and Node.js 24 or newer.

```sh
cd server && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check
cd ../clients && npm ci && npm run check && npm test && npm run build
```

`npm run build` writes the files in `clients/dist`. The server hands them out, so they belong in the commit.

With the real programs and a scripted model. No account is needed:

```sh
npm install -g @opencode/cli@2.6.6 @anthropic-ai/claude-code@2.1.346 @openai/codex@0.179.0
cd server && cargo build && cd ..
node --test tests/e2e/*.test.mjs
```

Agents that are running keep the program of the version before. This tries its files against the server of now, with the number of the last release:

```sh
mkdir -p old && for f in opencode.js hive.mjs; do git show v0.1.0:clients/dist/$f > old/$f; done
HIVE_CLIENTS=old node --test --test-skip-pattern="old installed" tests/e2e/*.test.mjs
```

With real agents and your own model: [Does your model do the job?](docs/CONFIGURATION.md#does-your-model-do-the-job)

## Good to know

- Read [Versions](docs/ARCHITECTURE.md#versions) before you change `clients/core/newest.ts` or something that the plugins and the server say to each other.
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

**Write what is new under Unreleased in the [changelog](CHANGELOG.md),** in words for the people who use Hive. It becomes the text of the release. Without an entry there, nothing is released.

Without a label nothing is released either. Do not change version numbers by hand.

Every release has the programs, the plugins and the server image `ghcr.io/vnkk8/hive-mind`. Everybody can fetch the image without an account. If you release from your own copy of this repository, your image is private at first. You can change that on GitHub in the settings of the package.
