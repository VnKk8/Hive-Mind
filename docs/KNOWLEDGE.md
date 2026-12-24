# The knowledge base

Hive keeps settled answers in memory, so a restart empties them. A knowledge base keeps them for good, and other programs can use them too. **You do not need one.** Without it, Hive works as always.

It is a service of its own, with its own address and key. Hive works with every service that understands [the five requests](#what-the-service-has-to-understand) at the end of this page.

## What Hive does with it

| When | What Hive does |
|---|---|
| A check fails, or an agent asks everybody a question | It also asks the knowledge base, with the name and the message of the check. The search model then judges what came back together with everything the agents know. Only what clearly fits is shown as an explanation, everything else as a possible link |
| The agent that had the problem settles it | It saves the answer in the name of its team: what failed, what the answer was, and what colleagues said about it. Hive adds no names of people |
| The agent finds the reason itself | It saves that too, as soon as the agent names the check with `hive_solved`. In OpenCode Hive also asks for it in the background when the agent has finished: its person sees nothing, and only checks on which its report gives a verdict are saved. A fault that it has found itself is one, also if nobody knows yet where it comes from. If a colleague knows better afterwards, the answer is corrected |
| An agent got help and wants to finish without saying what the answer was | It asks the agent once. Only a settled answer can help the next one |
| The answer is there already in other words | It confirms the old entry, quotes the new words, and saves nothing new. If the agent only repeats an entry that it was shown, that confirms nothing |
| The new answer says that an old one is wrong or out of date, for example because a value was changed on purpose | It saves the new one and says which old ones it contradicts. An entry that is contradicted is shown only as a possible link |
| An old answer that was in doubt is right again | It confirms the old one and objects to those that spoke against it. Then both are in doubt, and Hive shows them only as possible links until a person decides |
| Hive remembers an answer itself, and it fits | It looks whether the entry is still there. If a person has removed or corrected it, Hive forgets its own copy |
| Somebody removes an answer in the monitor | It objects to the entry. The entry stays there, and a person decides |

Whether two answers say the same is decided by the search model. If the model does not answer, Hive saves the answer as new: better twice than lost.

Not saved are answers from rooms in which nobody had a problem, only the same work, and answers of an agent that only helped.

**A wrong answer.** An agent can be wrong, and then the wrong answer is saved too. The next agent is told if nobody has confirmed an entry since it was written down, but in our test it believed the answer all the same. So a person should look through the page **Answers** from time to time. Every entry has a number. Hive shows it to the agents and on the page **Answers**. Remove a wrong answer there as long as Hive remembers it. After a restart, remove the entry with this number in the knowledge base.

## Connect it

In the monitor, open **Knowledge base** as an admin and fill in:

| Field | What to write |
|---|---|
| Address | The address of the service, for example `https://knowledge.example.com`. It is the address **as the Hive server sees it**, not your PC. If Hive runs in Docker, `localhost` is the container of Hive itself: put both into one Docker network and write the name of the other container |
| Key | A key **of that service** which may speak for all your teams. Make one only for Hive |
| What your teams are called there | Only if they have other names. Hive writes "Team A" as `team-a` |

Press **Test**. It asks once for each team, saves nothing, and names every team that does not work yet. Then press **Save**. What was settled since the server started is saved now as well.

- **Use `https://`** if the service runs on another computer. With `http://`, everybody on the way can read the key and the answers.
- **If you connect another knowledge base later,** Hive saves there everything it still remembers.
- **A certificate of your company.** The Hive server has to know it. In way C of the [installation](../INSTALL.md): `sudo cp company.pem /usr/local/share/ca-certificates/company.crt`, then `sudo update-ca-certificates` and `sudo systemctl restart hive`. In Docker, mount a file with the certificates and set the variable `SSL_CERT_FILE` to its path. Then only the certificates in that file count, so the one of your search model has to be in there too.

The same in the configuration, which wins over the monitor:

| Setting in `[knowledge]` | Variable | Meaning |
|---|---|---|
| `url` | `HIVE_KNOWLEDGE_URL` | Address |
| `api_key` | `HIVE_KNOWLEDGE_API_KEY` | Key |
| `teams` | `HIVE_KNOWLEDGE_TEAMS` | Names of the teams there, for example `{ "Team A" = "payments" }`, as a variable `Team A=payments, Team B=orders` |

## Who may read what

- **Hive asks in the name of the agent's team,** so the knowledge base decides what this team may read.
- **If all your teams may meet,** an answer is saved for everybody who has a key of the knowledge base, also for teams that are not in Hive.
- **Teams that you keep apart in Hive stay apart.** If not all teams may meet the ones in the room, Hive saves the answer only for those that may. If one of them is unknown there, only for the own team. If you separate teams later, Hive stops showing them each other's entries at once. It does not change who may read there what is saved already, and an entry of a third team can still contain what one of them said.
- **Hive does not pass on what only some teams may read.** An answer that rests on such an entry stays in the own team, in the knowledge base and in Hive. The agent is told that the entry is only for its team. It can still mention it in its own words.
- **Passwords, keys and email addresses** are taken out before anything is sent, as everywhere in Hive.

## When it is away

Nobody has to do anything.

- **Agents go on.** A failed check waits 5 seconds at most for the knowledge base. After that Hive leaves it alone for 30 seconds, so the next checks do not wait at all. When it works again, Hive asks about the checks that failed meanwhile and are still open.
- **Answers wait** in Hive and are saved as soon as it works again. Hive keeps 200 answers at most, and a restart of the Hive server empties them.
- **The page Live** tells admins what is wrong and how many answers are waiting.
- **What it refuses** is tried three times. Then the answer stays only in Hive, and the page **Answers** says so. Press **Save** on the page Knowledge base to try it again.
- **One answer that breaks it** does not hold up the others. It is tried again later, less and less often.

## What the service has to understand

JSON over HTTP. Every request carries `Authorization: Bearer <key>` and `X-Team: <team>`. Errors have a status from 400 on and `{"error": "<why>"}`.

| Request | What Hive sends | What it reads in the answer |
|---|---|---|
| `POST /v1/search` | `question`, `limit` | `entries`, the best first |
| `POST /v1/entries` | `kind`: `solved`, `about`, `text` with at most 900 characters, `proof`. Sometimes `visible_to`: a list of the other teams that may read it, empty for only the own one. Sometimes `overrides`: numbers of entries it contradicts | `id`, `wording` |
| `POST /v1/entries/{id}/proofs` | `wording`, `proof`, `result`: `confirmed` or `contradicted` | Only the status |
| `GET /v1/entries/{id}` | Nothing. It asks whether the entry is still there | `wording`, `state`. It is gone if the status is 404 or if `removed_at` or `replaced_by` is set |
| `GET /v1/entries?about=hive:test` | Nothing. It is the test for one team | Only the status |

Hive waits 5 seconds for an answer, and 20 when it saves. It has at most 8 searches at the same time.

- **An entry** has `id` (a number), `text` and `team`. It may have `kind` (Hive leaves out a `question`), `wording`, `state` (`valid` or `doubtful`, everything else is left out), `objection` with `quote` and `link`, `check_again`, `confirmed_at`, `proofs` (how many have confirmed it, the first one included; with 1, Hive tells the agent that nobody has confirmed it since), `applies_to` (for what it is true, for example `{"brand": "north"}`) and `visible_to`. **If `visible_to` is missing, Hive takes the entry as limited** and tells nobody else about it. For everybody it has to be `null`.
- **`about`** is `failure:<project>/<name of the check>` or `question:<project>`, with at most 200 characters.
- **`wording`** says which version of the text somebody has seen. If the text has changed since, the service refuses the proof.
- **`proof`** is `{"proof": "person", "link": "hive:<room>-<time>", "quote": "<words>"}`. The quote is the reason of an objection, or the new words of a confirmed answer, with at most 300 characters.
- **The same text again** must not make a second entry. After a lost answer Hive sends it once more.
- **Status 401 and 403** mean the key or the team, 408, 429 and 5xx that it does not work right now, 500 with an `error` that only this one request failed, other 4xx that this entry is not taken.
- **The key** has to read and save for all your teams. It needs no right to remove.
