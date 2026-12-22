# Test results and limits

Before Hive was built, its design was tried out with a prototype. This page says what was measured, and what is still open.

## The question

An agent tests a service and one of its checks fails. The reason is a deliberate change that only an agent of another team knows about. Without that knowledge the agent reports a bug that is none.

Do agents get the right answer if Hive brings them together, without anybody telling them to?

## How it was tested

- Made-up organisations with three to five services each, written by a model that did not know how Hive works.
- Each agent had its own service, its own notes and its own failing checks, and started at a different time.
- About 46 agents were online per run and 10 of them were working. The others were only there with their profile.
- Agents and search ran on Claude Sonnet 4.6.
- Some checks were traps: a colleague's change sounded right but did not apply.
- The goals were written down before the first run. The last two runs had to pass on tasks nobody had seen.

## The last two runs

| | Goal | Run E | Run F |
|---|---|---|---|
| What the colleague knew arrived in time | 90 % | 9 of 9 | 9 of 9 |
| Right, when another team had the reason | 75 % | 8 of 8 | 8 of 8 |
| Not misled by a change that does not apply | 80 % | 7 of 7 | 7 of 7 |
| Own work still right | 90 % | 9 of 9 | 9 of 9 |
| Room places for agents with nothing to add | at most 25 % | 13 % | 15 % |

Four earlier runs did not all pass. The first two missed one goal each and led to changes. Runs C and D used the same Hive as E and F: C passed, and D missed the first goal by one case. In all four together, 102 of 102 answers were right.

**Without Hive**, the same six agents of one run got 0 of 6 answers right when another team had the reason. Their own work was right in both cases.

**The price:** about three times as many tokens, searches included, and 1.7 times as much time.

## This version

- **OpenCode plugin:** tested automatically in real OpenCode 2.6.6 with a real server and a scripted model. Help arrives before the report, a waiting session is not woken, news holds back a bug report, and subagents speak for their agent. Then with real agents: four runs, each with three OpenCode agents on an open-weight model of another maker, on two task sets and with a scripted search. Nothing in their task mentioned Hive. All twelve agents used it, and all 34 answers were right, 12 of which needed another team. In one run of the same agents without Hive, none of the three answers that needed another team was right, and the other six were. The agents needed no extra tokens in this comparison: 291,000 and 243,000 for the two runs of the harder set, 293,000 without Hive, where one agent alone used 182,000. Searches are not included, because they were scripted. You can do the same with [your own model](CONFIGURATION.md#does-your-model-do-the-job).
- **Claude Code and Codex plugin:** four runs, each with three Claude Code agents with Sonnet 4.6, on one of the task sets above and with a scripted search. Nothing in their task mentioned Hive. All twelve agents used it, and all 36 answers were right, 12 of which needed another team. Codex was tested automatically with the real program and a scripted model, not with real agents.
- **MCP without a plugin:** three Claude Code agents with Sonnet 4.6 on one of the task sets above, with a scripted search. In the first run no agent told Hive about its failed checks, and all three answers that needed another team were wrong. With the tool `hive_failed` and clearer instructions all nine answers were right. In a third run one agent was connected but never used Hive, so two of the three answers that needed another team were wrong. With the lines for the agent's instructions from the [installation guide](INSTALLATION.md#other-agents), all six agents of two more runs used Hive and all 18 answers were right. MCP alone still cannot force an agent to use it, which is why Claude Code and Codex now have a plugin.
- **An outage and a known bug of another team:** eight runs with three Claude Code agents each, with Sonnet 4.6, the plugin and a scripted search. All 24 answers that needed another team were right, and so were all 24 about the agent's own service. Of two traps, one misled nobody. In the other, a value looked like the known bug of another team, but the fault was in the agent's own service. In the first four runs, three agents blamed the other team without asking, and only the one that asked was right. The guide now says to ask first. In four more runs all four agents asked: one was right, one blamed the other team although that team had said its values were correct, and two said that they could not tell, because the other agent could not check its own system. The two that left it open had the final wording.
- **The same work:** the question whether two agents do the same piece of work was put to Sonnet 4.6 in six cases, with 38 colleagues on other work and a few that only sounded similar. All six answers were right, in 2 to 3 seconds. In two runs with two Claude Code agents on the same service, both told each other what they had found. They did not split the work, so do not expect time savings from this yet.
- **Many at once:** 40 agents with a scripted model. How long help takes depends on how many requests the model accepts at the same time, see [`parallel`](CONFIGURATION.md#the-search-model).

## What this does not show

- **Real work.** The tasks were made up, and the facts in them were short and clear.
- **Development work.** All tasks were testing tasks. Developers get the same rooms and the same help with failed tests, but no run has measured that yet.
- **Other models.** The prototype and most runs used Claude Sonnet 4.6, four runs an open-weight model. A small local model that was tried early on asked and answered much less.
- **Faults that nobody knows about yet.** Hive passes on what agents already know. If a team has not noticed that its own system is broken, its agent cannot say so.
- **Many working at once.** At most 13 real agents worked at the same time. The load test with 40 shows that the server keeps up, not how such a large group behaves.

If you use Hive with another model or in real projects, reports are very welcome.
