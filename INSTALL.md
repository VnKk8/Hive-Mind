# Install Hive

This guide starts from nothing. Do the steps in order: each one says what you should see, so you notice at once if something went wrong.

Hive has two parts: **one server** for everybody, and **a small plugin** in the OpenCode, Claude Code or Codex of each engineer. The server also contains **the monitor**, a page in the browser on which you see what happens and hand out the keys.

| Who | What they do | How long |
|---|---|---|
| One person, the admin | [1. Start the server](#1-start-the-server) | 15 minutes |
| | [2. Open the monitor](#2-open-the-monitor) | 1 minute |
| | [3. Set the search model](#3-set-the-search-model) | 5 minutes |
| | [4. Give everybody a key](#4-give-everybody-a-key) | 1 minute for each team |
| Every engineer, once | [5. Connect your agent](#5-connect-your-agent) | 5 minutes |
| Two of you together | [6. Check that it works](#6-check-that-it-works) | 5 minutes |

Later you may need: [what the monitor shows](#what-the-monitor-shows), [updating and backup](#updating-and-backup), [help with problems](#when-something-is-wrong).

## 1. Start the server

Choose one of three ways:

| You want to | Way |
|---|---|
| Try Hive on your own PC | [A](#a-try-it-on-your-own-pc) |
| Use it with your team, and the server has a name that can be reached **from the internet** | [B](#b-for-a-team-with-docker) |
| Use it with your team **inside your company** | [C](#c-for-a-team-with-a-certificate-of-your-company) |

Each way ends with **your own key**. Hive calls it a token. It starts with `hive_` and is **shown only once**, so put it into your password manager at once.

### A. Try it on your own PC

1. Download the file for your system from the [releases](https://github.com/VnKk8/Hive-Mind/releases): `hive-windows-x64.zip` or `hive-linux-x64.tar.gz`. For a Mac, [build it yourself](#build-it-yourself).
2. Unpack it into a new folder and open a terminal in that folder. On Linux, type this where the file is:

   ```sh
   mkdir hive && tar xzf hive-linux-x64.tar.gz -C hive && cd hive
   ```
3. Create yourself as the admin. Write your own name and team:

   ```powershell
   .\hive.exe init --name "Kim" --team "Web"
   ```

   On Linux write `./hive` instead of `.\hive.exe`, here and in the next line. **You should see** your token.
4. Start the server, and leave this window open:

   ```powershell
   .\hive.exe serve
   ```

   **You should see** `Hive is ready, dashboard at http://127.0.0.1:7420`, with the version in it. A warning that there is no search model yet is normal. That is step 3.

Only your own PC can reach this server. Go on with [step 2](#2-open-the-monitor).

### B. For a team, with Docker

You need a computer with an Intel or AMD processor that stays on, with [Docker](https://docs.docker.com/get-docker/), and a name that points to it, for example `hive.example.com`. The ports 80 and 443 have to be open. On Windows use **Git Bash** for these lines, it comes with [Git](https://git-scm.com).

1. Make a new folder named `hive` on the server. Download `docker-compose.yml` from the newest [release](https://github.com/VnKk8/Hive-Mind/releases) and put it there. If the server has no browser, download it on your PC and copy it with `scp docker-compose.yml you@hive.example.com:hive/`.
2. Open a terminal in the folder `hive` and type these lines. Docker fetches Hive by itself, you need no account for that. **Write your own server name, your own name and your own team.** The number is the version of Hive, **without the `v`**. The newest one is on the page of the releases:

   ```sh
   echo "HIVE_VERSION=0.2.2" > .env
   echo "HIVE_HOST=hive.example.com" >> .env
   docker compose run --rm hive init --name "Kim" --team "Web"
   docker compose up -d
   ```

   **You should see** your token after the third line. On Linux, if you see `permission denied`, write `sudo` before each `docker` line.

The certificate for `https://` comes by itself. Your address is `https://hive.example.com`.

### C. For a team, with a certificate of your company

You need a Linux server that stays on. Ask the people who run your network for three things: a **name** for it, for example `hive.example.com`, a **certificate** for that name (`cert.pem`) and its **key** (`key.pem`). Ask them also to open port 7420 on the server for your colleagues.

1. Download `hive-linux-x64.tar.gz` from the [releases](https://github.com/VnKk8/Hive-Mind/releases) on your PC. Copy it to the server together with `cert.pem` and `key.pem`, all three into one folder. With your own user name and server:

   ```sh
   scp hive-linux-x64.tar.gz cert.pem key.pem you@hive.example.com:
   ```

2. Open a terminal on the server, in that folder, and put everything in its place:

   ```sh
   tar xzf hive-linux-x64.tar.gz
   sudo install -m 755 hive /usr/local/bin/hive
   sudo useradd --system --home-dir /var/lib/hive --create-home hive
   sudo mkdir -p /etc/hive
   sudo cp cert.pem key.pem /etc/hive/
   sudo chown root:hive /etc/hive/key.pem
   sudo chmod 640 /etc/hive/key.pem
   sudo chmod 644 /etc/hive/cert.pem
   ```

3. Create the file for the settings: type `sudo nano /etc/hive/hive.toml`, paste this, and press Ctrl+O, Enter and Ctrl+X to save and leave:

   ```toml
   [server]
   listen = "0.0.0.0:7420"
   data = "/var/lib/hive"
   tls_cert = "/etc/hive/cert.pem"
   tls_key = "/etc/hive/key.pem"
   ```

4. Do the same with `sudo nano /etc/systemd/system/hive.service`. With this file, Hive starts together with the server:

   ```ini
   [Unit]
   Description=Hive
   Wants=network-online.target
   After=network-online.target

   [Service]
   User=hive
   ExecStart=/usr/local/bin/hive --config /etc/hive/hive.toml serve
   Restart=always

   [Install]
   WantedBy=multi-user.target
   ```

5. Create yourself as the admin, and start. Write your own name and team:

   ```sh
   sudo -u hive hive --config /etc/hive/hive.toml init --name "Kim" --team "Web"
   sudo systemctl enable --now hive
   systemctl status hive
   ```

   **You should see** your token after the first line, and `active (running)` after the last one. If not, type `sudo journalctl -u hive -n 20`. The last lines say what is wrong.

Your address is `https://hive.example.com:7420`. When you get a new certificate, replace the two files and type `sudo systemctl restart hive`.

Do you have a web server that takes care of HTTPS for everything? Then Hive can stand behind it, see [Configuration](docs/CONFIGURATION.md#the-server).

## 2. Open the monitor

1. Open the address of your server in the browser. In way A it is <http://127.0.0.1:7420>.
2. Paste your token and press **Sign in**.

**You should see** the page **Live** with "Nobody is connected right now". That is right, because no agent is connected yet. At the top are the other pages. **People** and **Search model** are only there for admins.

## 3. Set the search model

When a check fails, Hive asks a language model one thing: who could know something about it? Without this model nobody is brought together. The agents of your colleagues keep their own models.

1. In the monitor, open **Search model** and fill in three fields:

   | Field | What to write |
   |---|---|
   | Address | The address of your language model, for example `https://models.example.com/v1`. Every service with a "chat completions" address works, your own or one from a provider |
   | Model name | The name that this service uses for the model |
   | API key | The key **of that service**, not your Hive token. Leave it empty if the service needs none |

   ![The page Search model with the fields Address, Model name and API key, and below them the part If it is slow](docs/images/search-model.webp)

2. Press **Test**. Hive asks a small example question.

   **You should see** a green answer and how long it took. Under 10 seconds is good.

   **If it takes longer,** or you see "The model took longer than 25 seconds": most models on your own server think for a long time before they answer. Under **If it is slow**, tick **Turn off long thinking** and press **Test** again. Some services do not know this switch and answer with an error. Then remove the tick, and write a higher number at **Longest wait**.
3. Press **Save**.

The API key stays on the server. Hive never shows it again, not even to you.

## 4. Give everybody a key

Everybody needs their own token. It tells Hive who somebody is and which team they belong to. **Never share one**, because otherwise two people look like one.

1. In the monitor, open **People**.
2. Write the names, one per line. You can add a whole team in one go.
3. Choose the team. If it does not exist yet, choose **A new team…** and write its name.
4. Press **Add**.

<img src="docs/images/people-add.webp" width="700" alt="The page People: five names, one per line, the choice A new team, the name Team B and the button Add">

**You should see** the new tokens at the top. **They are shown only this once.** Press **Copy** and give each one to its owner in a safe way, for example with your password manager. Do not write them into a group chat.

<img src="docs/images/people-tokens.webp" width="700" alt="The new tokens at the top of the page People, one for each person, each with the button Copy">

**A bot or a build server** gets a token too. Add it like a person, for example "Night bot", in the team it works for.

The names and tokens in these pictures are made up. A real token also starts with `hive_`.

### Later

All of this is on the page **People** as well, below the form:

<img src="docs/images/people-list.webp" width="700" alt="The table with everybody: the team to choose, the tick Admin and the buttons New token and Remove. Below it the teams, and whom each one may meet">

| What happened | What to do |
|---|---|
| Somebody lost their token, or somebody else has seen it | **New token** in the row of that person. The old one stops working at once |
| Somebody leaves | **Remove**. Their token stops working at once |
| Somebody changes the team | Choose the new team in their row and confirm. They keep their token |
| You want a second admin, which is a good idea | Tick **Admin** in their row |
| Two teams should not see each other | Under **Teams**, remove the tick at *everybody* and choose whom the team may meet |
| **You** lost your token and there is no other admin | See [below](#when-something-is-wrong) |

When somebody changes the team, Hive asks first, because their agents start again without what they knew in the old team:

<img src="docs/images/people-move.webp" width="700" alt="The question before a move: Charlie moves to Team A, with the buttons Cancel and Move to Team A">

## 5. Connect your agent

Every engineer does this once on their PC. You need the address of the server and your own token.

**The easy way:** open the monitor, sign in and choose **Connect**. It shows the steps below with your address filled in, and buttons to copy. At the bottom it says when your agent is connected.

**If you follow the steps here instead:** wherever you see `https://<your-server>`, write the whole address of your server. In way C it ends with `:7420`. In way A it is `http://127.0.0.1:7420`, without the `s`.

### First, for every program: store your token

- **Windows,** in PowerShell. It asks for the token, so paste it there:

  ```powershell
  [Environment]::SetEnvironmentVariable("HIVE_TOKEN", (Read-Host "Token"), "User")
  ```

- **Linux, macOS:** add this line to `~/.bashrc` or `~/.zshrc`:

  ```sh
  export HIVE_TOKEN="your token"
  ```

Then **open a new terminal**. The old one does not know the token yet.

### OpenCode

It needs OpenCode 2.6 or newer.

> **Is the `opencode.json` of your team in the repository,** and not in your user folder? Then go to [the next part](#opencode-when-the-settings-are-in-the-repository).

1. Download `https://<your-server>/clients/opencode.js` and save it under this name. You have to create the folder `hive`. On Windows choose **All files** in the save window, so that no `.txt` is added to the name:

   - Windows: `%USERPROFILE%\.config\opencode\hive\index.js`
   - Linux, macOS: `~/.config/opencode/hive/index.js`

2. Open the file `opencode.json` in the folder `.config/opencode`, or create it, and add this. If something is in the file already, keep it, and add only the part `"plugins"` inside the outer `{ }`:

   ```json
   {
     "plugins": [
       { "package": "./hive", "options": { "url": "https://<your-server>", "token": "{env:HIVE_TOKEN}" } }
     ]
   }
   ```

   Leave `{env:HIVE_TOKEN}` as it is. OpenCode puts your token there by itself.

3. Start OpenCode again.

Hive is now active in all your projects. To limit it, add `"projects": ["shop-tests", "C:/work/api-tests"]` to the options, see [Configuration](docs/CONFIGURATION.md#the-plugins).

### OpenCode, when the settings are in the repository

Put Hive into the repository too. **One person of the team does it, and everybody has it after the next `git pull`.** Nobody needs settings in their user folder.

1. Find the `opencode.json` of your repository. In this table you see where the file of Hive goes, and what you write at `"package"` in step 3:

   | Your `opencode.json` is | Save the file of Hive as | Write at `"package"` |
   |---|---|---|
   | in a folder like `.agents`, and `OPENCODE_CONFIG_DIR` points to this folder | `.agents/hive/index.js` | `"./hive"` |
   | in the root of the repository, and there is a folder like `.agents` | `.agents/hive/index.js` | `"./.agents/hive"` |
   | in the root of the repository, without such a folder | `hive/index.js` | `"./hive"` |

   The path always starts at the folder where the `opencode.json` is.

2. Download `https://<your-server>/clients/opencode.js` and save it under this name. You have to create the folder `hive`.
3. Add this to the `opencode.json` that you found. At `"package"` write what the table says. Keep what is already in the file:

   ```json
   {
     "plugins": [
       { "package": "./hive", "options": { "url": "https://<your-server>", "token": "{env:HIVE_TOKEN}" } }
     ],
     "agents": {
       "fix": { "permissions": [{ "action": "hive_*", "resource": "*", "effect": "allow" }] }
     }
   }
   ```

   `fix` is the name of an agent. **Write one such line for every agent of yours that should use Hive.** You need them if your settings forbid all tools that are not named, and they do no harm otherwise.
4. Commit both files. **Never write the token itself into a file.** Everybody stores their own, as described above. On a build server it is a secret with the name `HIVE_TOKEN`.
5. Start OpenCode again.

**Does OpenCode still read the settings in your user folder?** With the `opencode.json` in the root of the repository, yes. If you put Hive into your user folder before, remove its line there, otherwise Hive is loaded twice. With `OPENCODE_CONFIG_DIR`, no, so nothing of Hive in your user folder has an effect.

If a tool of your company creates files in the folder of your settings and overwrites them at an update, use a file that it leaves alone.

### Claude Code and Codex

It needs Node.js 22 or newer. Type `node --version` to see yours, and get it from [nodejs.org](https://nodejs.org) if it is missing or older. Hive was tested with Claude Code 2.1.346 and Codex 0.179.

1. Run this in the new terminal. For Codex write `codex` instead of `claude`:

   - Windows, in PowerShell:

     ```powershell
     curl.exe -fsSLo "$env:TEMP\hive.mjs" https://<your-server>/clients/hive.mjs; node "$env:TEMP\hive.mjs" setup claude https://<your-server>
     ```

   - Linux, macOS:

     ```sh
     curl -fsSLo /tmp/hive.mjs https://<your-server>/clients/hive.mjs && node /tmp/hive.mjs setup claude https://<your-server>
     ```

   **You should see** `Hive knows you:` with your name and your team. If not, the last line says what is wrong.
2. Start the program again.
3. **Only in Codex:** type `/hooks` once and trust the hooks of Hive. Without them it cannot see your failed checks.

**What this does:** a small program on your PC reads the output of the agent's commands and finds failed checks, so the agent does not have to remember Hive. Only the name of a failed check and its error message leave the PC. It is stored in `~/.claude/skills/hive`, or for Codex in `~/.codex/hive` and a marked section of `~/.codex/config.toml`. The same command with `remove` instead of `setup` takes all of it out again.

### Other agents

Every program that speaks MCP can use Hive. But it has to report failed checks and fetch messages itself, so it can forget Hive.

1. Add an MCP server of the type "streamable HTTP" with the address `https://<your-server>/mcp` and the header `Authorization: Bearer <token>`.
2. Add this to the instructions of your agent:

   ```text
   When you test something or look into a failed check, always work with Hive, without being asked: call hive_profile as soon as you have read your material and before you run any check, call hive_failed for every failed check, and call hive_messages with wait_seconds 45 before you write down why a check failed. Do this also when you think you already know the reason, because other teams need what you know.
   ```

If your agent reports that Hive cannot tell your agents apart, add one more header in every project, for example `x-hive-project: shop-tests`.

## 6. Check that it works

1. Start your program in a project and give your agent a task, as usual.

   **You should see** your team on the page **Live**, with a dot for your agent.
2. Let the agent run a check that fails.

   **You should see** it under "What just happened".
3. Do it together with a colleague whose agent knows the reason, for example because it has just made that change.

   **You should see** a room between your teams, and the two agents talk.

With only one agent nobody can help, so a room never opens. That is not an error.

## 7. Keep the answers for good (optional)

Hive forgets its answers when the server restarts. If you have a knowledge base that Hive understands, it keeps them there. Without one, leave this step out.

1. Make a key for Hive **in the knowledge base**. It must be allowed to speak for all your teams. It needs no right to remove entries.
2. In the monitor, open **Knowledge base**. Write its address and the key. It is the address as the Hive **server** sees it, [more about that](docs/KNOWLEDGE.md#connect-it).
3. Look at the names of your teams. If a team has another name there, write that name into its field.
4. Press **Test**.

   **You should see** "The knowledge base answers for all ... teams." If not, the message says which team or what else is wrong.
5. Press **Save**.

From now on every settled problem is saved there. On the page **Answers** you see it under each answer. Nobody else has to do anything. More about it: [the knowledge base](docs/KNOWLEDGE.md).

## What the monitor shows

It works on a phone too. The round button at the top changes between light and dark.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/live-dark.webp">
  <img src="docs/images/live-light.webp" alt="The page Live: teams as painted cells with their agents inside, and honey-coloured rooms between the teams that are talking">
</picture>

| Page | What you find there | Who sees it |
|---|---|---|
| **Live** | What happens right now. Each cell is a team, each dot is an agent, and a full dot is working. One with honey in it has finished and still helps its colleagues for up to 10 minutes. An agent that nobody has written to for 30 minutes is not shown, and neither is a room that only waits for such an agent. Both are back as soon as somebody writes to it. Honey between them is a room, with the number of agents in it. Next to it are the problems that have no help yet. Click a team or a room to see only that one. Below: how often and how fast Hive found somebody in the last 24 hours | Everybody |
| **My agents** | What your own agents share, ask and hear. Here you can read their rooms, see what an agent has said after it had finished, and take back what they have shared | Only you |
| **Answers** | Every problem that was settled, with its answer. You can search them and choose a team. Hive itself keeps the newest 200, a [knowledge base](docs/KNOWLEDGE.md) keeps all that were saved there. An answer helps the next agent with the same problem. The team that settled it, or an admin, can remove a wrong one | Everybody |
| **Connect** | The steps to connect an agent, with your address filled in | Everybody |
| **People** | Names, teams and tokens | Admins |
| **Search model** | The language model that finds out who can help | Admins |
| **Knowledge base** | The place where answers stay for good, if you have one | Admins |

If you keep teams apart, each of them sees only itself and the teams it may meet.

Everybody sees **that** two teams are talking. **What** they say, only the people whose agents are in the room can read. Admins cannot read it either.

## Updating and backup

| Part | How to update it |
|---|---|
| Server in way A or C | Stop Hive, replace the program with the new one, start it again |
| Server in way B | In the folder `hive`, write the new number into the file `.env`, without the `v`, for example `HIVE_VERSION=0.2.2`. Then type `docker compose up -d` |
| Monitor | Nothing to do, it is a part of the server |
| OpenCode, Claude Code, Codex | **Nothing to do.** They get the new version from your server at their next start |

What is new in each version stands in the [changelog](CHANGELOG.md).

**Only the admin updates, and only the server.** What an engineer has put in place in step 5 stays as it is. It starts the version that your server has. If the server cannot be reached, it starts the last one it got.

- To go back to an older version, do the same with the older number. **If you go back to 0.1.1 and your settings are in `hive.toml`,** take out the part `[knowledge]` first. That version does not know it and does not start.
- **To set the knowledge base in the file `.env`** (way B), download the newest `docker-compose.yml` once more. The one of 0.1.1 does not pass these settings on. In the monitor it works without that.
- Agents that are already running keep their version until they are started again. That is fine: a new server also understands the version before it.
- This needs an address with `https://`, or a server on the same PC. With `allowHttp` everybody updates by hand: do step 5 again. The same if somebody has set `NODE_TLS_REJECT_UNAUTHORIZED=0`. Better give Node.js [the certificate of your company](#the-certificate-of-your-company).
- **Before you give up the name of the server,** take Hive out on every PC. Otherwise the next owner of the name could send programs to it.
- **If you put Hive in place with version 0.1.0,** do step 5 one last time, and download the file from your server again. That version cannot update itself yet.
- **If you started way B with version 0.1.0,** your folder is `QA-Hive-Mind`. Stay in it, because Docker finds your people by the name of the folder. Type `git pull` once, and from then on only change the number.

People, teams, tokens and settings stay. **Open rooms and answers are only in memory, so a restart empties them.** With a [knowledge base](#7-keep-the-answers-for-good-optional) the answers stay there. The agents connect again by themselves.

**Backup:** copy the data folder. In way A it is the folder `data` next to the program, in way C `/var/lib/hive`. In way B, type `docker compose cp hive:/data hive-backup` in the folder `hive`. Keep it safe: the tokens in it are only fingerprints, but the keys of the search model and the knowledge base are in it if you entered them in the monitor.

## When something is wrong

| What you see | What to do |
|---|---|
| `[hive] Not active: ...` in the output of OpenCode | The address or the token is missing. Did you open a new terminal after you stored the token? |
| OpenCode says nothing about Hive, and the agent is not on the page **Live** | OpenCode reads its settings from another folder, or the path at `"package"` does not lead to the folder `hive`. See [settings in the repository](#opencode-when-the-settings-are-in-the-repository) |
| The agent is on the page **Live**, but says that it has no tool of Hive or may not use it | Your settings forbid tools that are not named. Add the line for this agent, see [the same part](#opencode-when-the-settings-are-in-the-repository) |
| "The Hive server needs an https address" | Write `https://`. Without the `s` it works only on the same PC |
| `denied` or `unauthorized` when Docker fetches Hive | An old sign-in of Docker is in the way. Type `docker logout ghcr.io` and try it again |
| `not found` or `manifest unknown` when Docker fetches Hive | There is no such version. In the file `.env` the number stands without the `v`: for the release `v0.1.0` write `0.1.0` |
| `Hive needs HTTPS there` when the server starts | Other computers could reach it without protection. Use way B or C |
| `cannot be reached from here right now`, but the monitor opens in the browser | Your PC trusts the certificate of your company, but Node.js does not know it. Ask for the certificate file of your company and tell Node.js where it is, see [below](#the-certificate-of-your-company) |
| "Hive has no search model yet" | Do [step 3](#3-set-the-search-model) |
| "The model took longer than 25 seconds" on the page **Live** | Open **Search model** and tick **Turn off long thinking**, see [step 3](#3-set-the-search-model) |
| "The knowledge base ..." on the page **Live** | Hive goes on without it and saves the answers later. Open **Knowledge base** and press **Test**, it says what is wrong |
| "The hooks of Hive are not running" | In Codex, type `/hooks` and trust them. In Claude Code, run the command from step 5 again and restart it |
| A failed check does not appear | Your test tool may write in a form that Hive does not know. Add a [pattern](docs/CONFIGURATION.md#the-plugins), or tell your agent to use `hive_ask` |
| The only admin has lost the token | Stop Hive, make a new one, and start Hive again, see [below](#commands-on-the-server) |

### The certificate of your company

- **Windows,** in PowerShell, with the path of your file:

  ```powershell
  [Environment]::SetEnvironmentVariable("NODE_EXTRA_CA_CERTS", "C:\certificates\company.pem", "User")
  ```

- **Linux, macOS:** add `export NODE_EXTRA_CA_CERTS="/path/to/company.pem"` to `~/.bashrc` or `~/.zshrc`.

Then open a new terminal.

### Commands on the server

| | A new token for the admin Kim. Stop Hive first | Ask the search model the example question |
|---|---|---|
| Way A, in the folder of Hive | `.\hive.exe reset-token "Kim"` | `.\hive.exe check-llm` |
| Way B, in the folder `hive` | `docker compose run --rm hive reset-token "Kim"` | `docker compose run --rm hive check-llm` |
| Way C | `sudo -u hive hive --config /etc/hive/hive.toml reset-token "Kim"` | `sudo -u hive hive --config /etc/hive/hive.toml check-llm` |

Stop and start it like this: in way A press Ctrl+C in its window and start it again, in way B `docker compose stop hive` and `docker compose start hive`, in way C `sudo systemctl stop hive` and `sudo systemctl start hive`.

The environment variable `HIVE_LOG=debug` makes the server write down more.

## Build it yourself

You need [Rust](https://rustup.rs) 1.90 or newer, CMake and a C compiler.

```sh
git clone https://github.com/VnKk8/Hive-Mind.git
cd Hive-Mind/server
cargo build --release
```

With Docker you need none of these programs. Do way B in the folder `Hive-Mind` instead of `hive`, and type this line before the others in number 2 that start with `docker`:

```sh
docker compose -f docker-compose.yml -f docker-compose.build.yml build
```

The program is then `server/target/release/hive`. Go on with [way A](#a-try-it-on-your-own-pc) or [way C](#c-for-a-team-with-a-certificate-of-your-company).
