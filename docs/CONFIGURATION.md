# Configuration

## The server

Hive reads `hive.toml` in the folder in which it is started, or the file given with `--config` or `HIVE_CONFIG`. [hive.example.toml](../hive.example.toml) shows every setting. Environment variables win over the file.

| Setting in `[server]` | Variable | Meaning |
|---|---|---|
| `listen` | `HIVE_LISTEN` | Address and port, by default `127.0.0.1:7420` |
| `data` | `HIVE_DATA` | Folder for people, teams and the search model, by default `data` |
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
| `timeout_seconds` | | By default 25 |

What is set here wins over the dashboard, which then shows it but cannot change it.

**Turn long thinking off.** Help has to arrive while the agent is still at work. The switch differs between services. Many self-hosted ones use:

```toml
[llm]
url = "https://models.example.com/v1"
model = "your-model"
body = { temperature = 0, chat_template_kwargs = { enable_thinking = false } }
```

**A different header**, for example for a gateway:

```toml
headers = { "api-key" = "..." }
```

**How much it uses.** For each failed check or question Hive asks about a few open profiles at a time, so the number of requests grows with the number of agents online and with the sessions closed in the last 24 hours (`keep_profiles_hours`), whose knowledge still counts. The dashboard shows requests and tokens.

## The OpenCode plugin

The options stand next to the plugin in `opencode.json`:

| Option | Meaning |
|---|---|
| `url` | Address of your Hive server |
| `token` | Your personal token, best as `"{env:HIVE_TOKEN}"` |
| `projects` | Hive is only active in these projects, by folder name or path. Without it: in all |
| `patterns` | Regular expressions for failed checks that Hive does not recognise |
| `reportTools` | Before these tools the agent looks once more whether help has arrived. Without it: tools that create issues, bugs, tickets or defects |
| `allowHttp` | Allow an address without HTTPS. Only inside a network you trust |

**Your own test output.** Hive recognises Playwright, Jest, Vitest, Mocha, Cypress, pytest, unittest, Cucumber, Robot Framework, Maven, Gradle, .NET and Go. The rules for Cypress, Robot Framework, Maven, Gradle, .NET and Go were written from their documented formats and not yet tried on real projects. For everything else, add a pattern. The group `name` is the check, `text` is what happened:

```json
"patterns": ["^FAILED CHECK (?<name>\\S+): (?<text>.+)$"]
```

**The last look.** When an agent wants to finish and help is still on the way, it waits for it, 45 seconds at most.
