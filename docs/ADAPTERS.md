# Hive for other agents

OpenCode is the first program with a plugin of its own. Everything is built so that others can follow, first of all Claude Code and Codex.

## Already possible: MCP

Every program that speaks MCP can connect today, see the [installation guide](INSTALLATION.md#claude-code-codex-and-other-agents). What a plugin adds:

| | Plugin | MCP |
|---|---|---|
| Failed checks | found in the output | the agent reports them with `hive_failed` |
| Messages | arrive at the next step | come with the next Hive tool, or with `hive_messages` |
| Looking once more before the end | on its own | the agent calls `hive_messages` and waits |
| Before a bug report | Hive holds it back if there is news | no |

## Writing an adapter

An adapter only has to notice what its program does. The rest is in [clients/core](../clients/core), which knows nothing about OpenCode:

| When | Call |
|---|---|
| The program starts | `new Hive({ url, token, log })`, one per program |
| A session is used | `hive.agent(sessionId, { project, kind })` |
| A command has finished | `agent.output(text)` finds failed checks and reports them |
| Before the model's next step | `agent.step()` returns the messages to show |
| The agent uses a Hive tool | `agent.tool(name, input)`, with the list in `core/tools.ts` |
| The agent wants to finish | `await agent.lastLook()`; if it returns something, let the agent go on |
| The agent waits for its person | `agent.idle()` |
| A session is deleted | `hive.remove(sessionId)` |

Three rules:

1. **Never disturb.** An error in Hive must not stop the work of the user, and a waiting session is never woken.
2. **Subagents** speak for the agent that started them.
3. The text in [shared/guide.md](../shared/guide.md) belongs in the agent's instructions.

[clients/opencode/index.ts](../clients/opencode/index.ts) shows all of it in about 200 lines. For Claude Code its hooks look like a good fit (after a tool, before the end of a turn), for Codex the same has to be checked first.

## Without the core

Programs in other languages can use the HTTP interface directly:

| Request | Meaning |
|---|---|
| `POST /v1/sessions` | Start a session: `{ client, project, kind }` |
| `GET /v1/stream?client=...` | Messages as server-sent events; also the sign of life |
| `POST /v1/sessions/{id}/problems` | Failed checks: `{ problems: [{ name, text }] }` |
| `POST /v1/sessions/{id}/progress` | Steps, and which messages were read |
| `POST /v1/sessions/{id}/tools/{tool}` | One of the Hive tools |
| `POST /v1/sessions/{id}/last-look` | Wait for help that is on the way |
| `DELETE /v1/sessions/{id}` | End the session |

Every request carries `Authorization: Bearer <token>`. Until version 1.0 this interface can still change.
