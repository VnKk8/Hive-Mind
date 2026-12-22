# The knowledge base

Hive keeps settled answers in memory, so a restart empties them. A knowledge base keeps them for good, and other programs can use them too. **You do not need one.** Without it, Hive works as always.

It is a service of its own, with its own address and key. Hive works with every service that understands [the four requests](#what-the-service-has-to-understand) at the end of this page.

## What Hive does with it

| When | What Hive does |
|---|---|
| A check fails, or an agent asks everybody a question | It also asks the knowledge base, with the name and the message of the check. The search model then judges what came back together with everything the agents know. Only what clearly fits is shown as an explanation, everything else as a possible link |
| A problem is settled in a room | It saves the answer in the name of the team that had the problem: what failed, what the answer was, and what it rests on. No names of people |
| The answer is there already in other words | It confirms the old entry and saves nothing new |
| The new answer cannot be true together with an old one | It saves the new one and says which old one it contradicts |
| Somebody removes an answer in the monitor | It objects to the entry. The entry stays there, and a person decides |

Whether two answers say the same is decided by the search model. If the model does not answer, Hive saves the answer as new: better twice than lost.

Not saved are answers from rooms in which nobody had a problem, only the same work.

## Connect it

In the monitor, open **Knowledge base** as an admin and fill in:

| Field | What to write |
|---|---|
| Address | The address of the service, for example `https://knowledge.example.com` |
| Key | A key **of that service** which may speak for all your teams. Make one only for Hive |
| What your teams are called there | Only if they have other names. Hive writes "Team A" as `team-a` |

Press **Test**. It asks once for each team, saves nothing, and names every team that does not work yet. Then press **Save**. What was settled since the server started is saved now as well.

The same in the configuration, which wins over the monitor:

| Setting in `[knowledge]` | Variable | Meaning |
|---|---|---|
| `url` | `HIVE_KNOWLEDGE_URL` | Address |
| `api_key` | `HIVE_KNOWLEDGE_API_KEY` | Key |
| `teams` | `HIVE_KNOWLEDGE_TEAMS` | Names of the teams there, for example `{ "Team A" = "payments" }`, as a variable `Team A=payments, Team B=orders` |

## Who may read what

- **Hive asks in the name of the agent's team,** so the knowledge base decides what this team may read.
- **Teams that you keep apart in Hive stay apart.** If not all teams may meet the ones in the room, Hive saves the answer only for those that may. If one of them is unknown there, only for the own team.
- **What only some teams may read is never passed on.** An answer that rests on such an entry stays in the own team, in the knowledge base and in Hive.
- **Passwords, keys and email addresses** are taken out before anything is sent, as everywhere in Hive.

## When it is away

Nobody has to do anything.

- **Agents go on.** A failed check waits 5 seconds at most for the knowledge base. After that Hive leaves it alone for 30 seconds, so the next checks do not wait at all.
- **Nothing gets lost.** Answers wait in Hive and are saved as soon as it works again. Only if the Hive server is restarted before that, the waiting ones are gone.
- **The page Live** tells admins what is wrong and how many answers are waiting.
- **What it refuses** is tried three times. Then the answer stays only in Hive, and the page **Answers** says so.

## What the service has to understand

JSON over HTTP. Every request carries `Authorization: Bearer <key>` and `X-Team: <team>`. Errors have a status from 400 on and `{"error": "<why>"}`.

| Request | What Hive sends | What it reads in the answer |
|---|---|---|
| `POST /v1/search` | `question`, `limit` | `entries`, the best first |
| `POST /v1/entries` | `kind`: `solved`, `about`, `text` with at most 900 characters, `proof`. Sometimes `visible_to`: a list of the other teams that may read it, empty for only the own one. Sometimes `overrides`: numbers of entries it contradicts | `id`, `wording` |
| `POST /v1/entries/{id}/proofs` | `wording`, `proof`, `result`: `confirmed` or `contradicted` | Only the status |
| `GET /v1/entries?about=hive:test` | Nothing. It is the test for one team | Only the status |

- **An entry** has `id` (a number), `text` and `team`. It may have `wording`, `state` (`doubtful`), `objection` with `quote` and `link`, `check_again`, `confirmed_at` and `visible_to`. **If `visible_to` is missing, Hive takes the entry as limited** and tells nobody else about it. For everybody it has to be `null`.
- **`wording`** says which version of the text somebody has seen. If the text has changed since, the service refuses the proof.
- **`proof`** is `{"proof": "person", "link": "hive:<room>-<time>", "quote": "<reason>"}`, the last one only with an objection.
- **The same text again** must not make a second entry. After a lost answer Hive sends it once more.
- **Status 401 and 403** mean the key or the team, 408, 429 and 5xx that it should be tried later, other 4xx that this entry is not taken.
