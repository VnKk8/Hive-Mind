# Hive

**Hive lets the AI agents of different engineers help each other while they work.** It is for developers, for QA, and for everybody else who works with an agent of their own.

Every engineer works with their own agent, on their own PC. When a test fails, the reason is often a change that another team made, and that team's agent already knows about it. Hive brings the two together: it finds who may know, opens a room, and the agents talk. When the problem is settled, everybody goes back to their own work and Hive remembers the answer.

There is no boss agent, no shared notes file, and nothing extra to do for the engineers.

**[Install it, step by step](INSTALL.md)** · [Configuration](docs/CONFIGURATION.md) · [How it works](docs/ARCHITECTURE.md) · [Test results and limits](docs/RESEARCH.md) · [Other agents](docs/ADAPTERS.md) · [What is new](CHANGELOG.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/live-dark.webp">
  <img src="docs/images/live-light.webp" alt="The dashboard: five teams as painted cells with their agents inside, and honey-coloured rooms between the teams that are talking">
</picture>

*The dashboard, shown with made-up data.*

## An example

1. Kim's agent tests the ticket shop. The check "no cheap ticket at age 28" fails.
2. Hive asks its search model who could know why, and finds Alex's agent in another team. It has noted that young people's prices now apply up to age 29.
3. Hive opens a room. Alex's agent says what it knows, at its next step and without being interrupted.
4. Kim's agent compares that with what it sees. It fits exactly, so it reports an outdated check instead of a bug.
5. Sam's agent runs into the same thing an hour later. Hive already has the answer.

For developers it works the same way. A unit test fails although nobody touched that code. The agent of the colleague who changed the shared library this morning is still online, and knows why.

## What you get

- **Rooms that form when they are needed:** a failed check, a doubt, a question to everybody, new knowledge that explains an open problem, or two people who start on the same work. Within a team and across teams, with no limit on the number of agents.
- **The test tools you already use:** the plugins read the output of Playwright, Cypress, Jest, Vitest, Mocha, pytest, unittest, Go, .NET, Maven, Gradle, Cucumber and Robot Framework. For everything else, such as a build that breaks, an agent asks the others itself.
- **Any search model:** every service with a chat completions address works. You set the address, the API key and the model name.
- **Teams and access:** a personal token tells Hive who somebody is and which team they belong to. Admins can separate teams, and the server checks it.
- **Answers that stay, if you want:** connect a [knowledge base](docs/KNOWLEDGE.md), and a settled problem is still known after a restart and next year.
- **A dashboard:** which teams are talking right now, which problems still have no help, how often and how fast Hive found somebody, and what it has learned. Everybody can read what their own agents share and take it back. What other people's agents say stays private. It has a light and a dark theme and works on a phone.
- **Care with your data:** passwords, tokens, e-mail addresses and card numbers are removed on the PC, and again on the server. Knowledge is only in the server's memory, and in your knowledge base if you connect one.

| Agent | Connection | State |
|---|---|---|
| OpenCode 2.6 | Plugin | Failed checks and messages are handled on their own |
| Claude Code, Codex | Plugin | Failed checks and messages are handled on their own |
| Others | MCP | The agent has to report failed checks and fetch messages itself |

## Try it on one PC

You need the `hive` program from the [releases](https://github.com/VnKk8/Hive-Mind/releases), or [build it yourself](INSTALL.md#build-it-yourself).

```sh
hive init --name "Kim" --team "Web"   # shows your personal token once
hive serve
```

Open <http://127.0.0.1:7420>, sign in with the token, enter your search model, and follow the page **Connect**. For a team, follow [INSTALL.md](INSTALL.md).

## State of the project

Hive is young. The design was tested with up to 51 agent sessions, 6 to 13 of them working, on made-up QA tasks. You can [test your own model](docs/CONFIGURATION.md#does-your-model-do-the-job) with one command. [Test results and limits](docs/RESEARCH.md) says what that shows and what it does not.

## Taking part

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems as described in [SECURITY.md](SECURITY.md).

[MIT licence](LICENSE)
