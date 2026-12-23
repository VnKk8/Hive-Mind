# Configuration

## The server

Hive reads `hive.toml` in the folder in which it is started, or the file given with `--config` or `HIVE_CONFIG`. [hive.example.toml](../hive.example.toml) shows every setting. Environment variables win over the file.

| Setting in `[server]` | Variable | Meaning |
|---|---|---|
| `listen` | `HIVE_LISTEN` | Address and port, by default `127.0.0.1:7420` |
| `data` | `HIVE_DATA` | Folder for people, teams, the search model and the knowledge base, by default `data` |
| `tls_cert`, `tls_key` | | Certificate and key for HTTPS, both as PEM files |
| `behind_proxy` | `HIVE_BEHIND_PROXY` | A proxy in front of Hive takes care of HTTPS |
| `keep_profiles_hours` | | How long the knowledge of a closed session can still help others, by default 24 |

If Hive can be reached from other computers, it only starts with a certificate or with `behind_proxy`. The personal tokens travel with every request.

A proxy must pass on long answers without collecting them first. For nginx: `proxy_buffering off;` and `proxy_read_timeout 1h;`.

## The search model

| Setting in `[llm]` | Variable | Meaning |
|---|---|---|
| `url` | `HIVE_LLM_URL` | Address, with or without `/chat/completions` at the end |
| `model` | `HIVE_LLM_MODEL` | Name of the model |
| `api_key` | `HIVE_LLM_API_KEY` | Sent as `Authorization: Bearer ...`; may be empty |
| `headers` | | More headers, for services with a different kind of sign-in |
| `body` | | Added to every request |
| `thorough_body` | | Added on top for the second, more careful look |
| `parallel` | | Requests at the same time, by default 20 |
| `timeout_seconds` | | The longest wait for an answer, by default 25, at most 600. Also on the page **Search model** |

What is set here wins over the dashboard, which then shows it but cannot change it.

**`parallel`** decides how many agents can be helped at the same moment. Measured with 40 agents online, a scripted model that needs about 6 seconds for a short answer, and two failed checks for each agent:

| Agents whose checks fail at the same moment | `parallel` | Help arrives after |
|---|---|---|
| 10 | 20 | 33 to 44 seconds |
| 10 | 40 | 22 to 33 seconds |
| 20 | 40 | 33 to 44 seconds |
| 40 | 20 | 130 to 152 seconds, so most agents will have finished without it |
| 40 | 60 | 44 to 55 seconds |

If your model can take more requests, raise it for a large team. If it takes fewer, lower it.

**When the model has too many requests** (status 429), Hive leaves it alone for the time it asks for in `Retry-After`, at most 10 minutes. A search waits up to 15 seconds for it. If it takes longer, the agents hear at once that there is no search right now, and work on by themselves.

### Does your model do the job?

The button **Test** on the page **Search model** asks one small question. This goes further: three real OpenCode agents test made-up services with your model, and some of their failed checks can only be explained by another team.

```sh
export HIVE_LLM_URL=http://localhost:8000/v1 HIVE_LLM_MODEL=your-model   # and HIVE_LLM_API_KEY, if it needs one. PowerShell: $env:HIVE_LLM_URL = "..."
node tests/model/run.mjs bikes      # an outage and a known bug in the system of another team
node tests/model/run.mjs theatre    # deliberate changes, and some that only sound as if they applied
```

It needs the source code, Node.js 24, a [built server](../INSTALL.md#build-it-yourself) and OpenCode 2.6. At the end it says which answers were right. Nothing of your own work is used, and your OpenCode settings stay as they are.

**Turn long thinking off.** Help has to arrive while the agent is still at work. On the page **Search model** you can tick **Turn off long thinking**. It sends the two switches that most self-hosted services know, `enable_thinking` and `thinking`. In the file it looks like this:

```toml
[llm]
url = "https://models.example.com/v1"
model = "your-model"
body = { temperature = 0, chat_template_kwargs = { enable_thinking = false, thinking = false } }
```

**A different header**, for example for a gateway:

```toml
headers = { "api-key" = "..." }
```

**How much it uses.** For each failed check or question Hive asks about a few open profiles at a time, so the number of requests grows with the number of agents online and with the sessions closed in the last 24 hours (`keep_profiles_hours`), whose knowledge still counts. The dashboard shows requests and tokens.

## The knowledge base

Optional. It keeps settled answers for good. The settings stand in [KNOWLEDGE.md](KNOWLEDGE.md#connect-it).

## The plugins

For OpenCode the options stand next to the plugin in `opencode.json`. For Claude Code and Codex they stand in `hive.json`, in the folder `~/.claude/skills/hive` or `~/.codex/hive`; `HIVE_URL` and `HIVE_TOKEN` win over the file.

| Option | Meaning |
|---|---|
| `url` | Address of your Hive server |
| `token` | Your personal token. In OpenCode best as `"{env:HIVE_TOKEN}"`; for the others leave it out and use the variable `HIVE_TOKEN` |
| `projects` | Hive is only active in these projects, by folder name or path. Without it: in all |
| `patterns` | Regular expressions for failed checks that Hive does not recognise |
| `reportTools` | Before these tools the agent looks once more whether help has arrived. Without it: tools that create issues, bugs, tickets or defects. Commands like `gh issue create` always count |
| `allowHttp` | Allow an address without HTTPS. Only inside a network you trust. The plugin then does not update itself |
| `update` | `false`: always run the file that you have installed. Without it: run the version that your server has. Not with `NODE_TLS_REJECT_UNAUTHORIZED=0`, because then anybody on the way could send a program |

**Your own test output.** Hive recognises Playwright, Jest, Vitest, Mocha, Cypress, pytest, unittest, Cucumber, Robot Framework, Maven, Gradle, .NET and Go. The rules were tested on real output of these tools, also in a terminal with colours and with `go test -json`. Gradle only shows the reason of a failure with `exceptionFormat = "full"`. For everything else, add a pattern. The group `name` is the check, `text` is what happened:

```json
"patterns": ["^FAILED CHECK (?<name>\\S+): (?<text>.+)$"]
```

**The last look.** When an agent wants to finish and help is still on the way, it waits for it, 45 seconds at most.

**A bug report.** Before an agent files a bug, Hive looks once more for news. If the agent found the bug without a failed check, Hive looks for somebody who knows about it now, with the title of the report.

**Very long output.** Claude Code and Codex shorten the output of a command to about 10,000 characters and leave out the middle. Most test tools repeat their failures at the end, so Hive still sees them. If yours does not, let it print less.
