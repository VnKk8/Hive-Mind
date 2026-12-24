//! The rules of the swarm, with a scripted search instead of a model.
use futures::future::BoxFuture;
use hive_server::{
    engine::Hive,
    llm::{Look, Problem},
    people::People,
    search::{Asker, Card, Hit, Hits, Kind, Search, Trouble, Turn},
    swarm::Push,
};
use serde_json::json;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// (word in the problem, word in the line, clearly fits). Agents with the same words after "same:" are stuck on the same thing.
#[derive(Default)]
struct Script {
    rules: Vec<(&'static str, &'static str, bool)>,
    slow: Duration,
    /// Questions without a card that has this word take much longer.
    fast: Option<&'static str>,
    broken: bool,
    /// Does not work at this moment.
    down: std::sync::atomic::AtomicBool,
    asked: Mutex<Vec<(Look, usize)>>,
    /// Every question that was held against the open problems, and these.
    held: Mutex<Vec<(String, Vec<String>)>>,
}

impl Search for Script {
    /// The same words after "work:".
    fn same_work<'a>(&'a self, me: &'a Card, others: &'a [Card]) -> BoxFuture<'a, Result<Vec<String>, Problem>> {
        let on = |c: &Card| c.working_on.split_once("work:").map(|w| w.1.to_string());
        let same = others.iter().filter(|c| on(me).is_some() && on(c) == on(me)).map(|c| c.id.clone()).collect();
        Box::pin(async move {
            tokio::time::sleep(self.slow).await;
            Ok(same)
        })
    }

    /// The same word after "about:".
    fn same_problem<'a>(&'a self, question: &'a str, open: &'a [String]) -> BoxFuture<'a, Result<Option<usize>, Problem>> {
        self.held.lock().unwrap().push((question.into(), open.to_vec()));
        let on = |t: &str| t.split_once("about:").map(|x| x.1.split_whitespace().next().unwrap_or_default().to_string());
        let at = on(question).and_then(|q| open.iter().position(|o| on(o).as_ref() == Some(&q)));
        Box::pin(async move {
            tokio::time::sleep(self.slow).await;
            if self.broken { Err(Problem::Failed("down".into())) } else { Ok(at) }
        })
    }

    fn fits<'a>(&'a self, askers: &'a [Asker], cards: &'a [Card], look: Look, _: Turn) -> BoxFuture<'a, Result<Hits, Problem>> {
        Box::pin(async move {
            self.asked.lock().unwrap().push((look, cards.len()));
            tokio::time::sleep(self.slow).await;
            if self.fast.is_some_and(|w| !cards.iter().any(|c| c.learned.iter().any(|l| l.contains(w)))) {
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
            if self.broken || self.down.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Problem::Failed("down".into()));
            }
            let mut hits = Hits::new();
            for a in askers {
                for t in &a.troubles {
                    let list = hits.entry((a.id.clone(), t.key.clone())).or_default();
                    for c in cards {
                        for l in &c.learned {
                            if let Some(r) = self.rules.iter().find(|r| t.text.contains(r.0) && l.contains(r.1)) {
                                list.push(Hit { card: c.id.clone(), kind: Kind::Knows, text: l.clone(), sure: r.2 })
                            }
                        }
                        for o in &c.stuck {
                            if let (Some(x), Some(y)) = (t.text.split_once("same:"), o.text.split_once("same:"))
                                && x.1 == y.1
                            {
                                list.push(Hit { card: c.id.clone(), kind: Kind::Stuck(o.key.clone()), text: o.text.clone(), sure: true })
                            }
                        }
                    }
                }
            }
            Ok(hits)
        })
    }
}

struct Lab {
    hive: Arc<Hive>,
    script: Arc<Script>,
    _dir: tempfile::TempDir,
}

fn lab(script: Script) -> Lab {
    lab_with(script, Duration::from_secs(3))
}
fn lab_with(script: Script, last_look: Duration) -> Lab {
    let dir = tempfile::tempdir().unwrap();
    let mut people = People::open(dir.path()).unwrap();
    for t in ["A", "B", "C", "D"] {
        people.add_team(t).unwrap();
        people.add_person(&format!("p{t}"), t, t == "A").unwrap();
    }
    let script = Arc::new(script);
    Lab { hive: Hive::new(people, script.clone(), Duration::from_secs(3600), last_look), script, _dir: dir }
}

impl Lab {
    fn join(&self, team: &str, learned: &[&str]) -> String {
        let id = self.hive.with(|s| s.open(&format!("p{team}"), &format!("client-{team}"), &format!("project-{team}"), "test", Instant::now())).unwrap();
        if !learned.is_empty() {
            assert_eq!(self.tool(&id, "hive_profile", json!({ "working_on": "tests", "learned": learned })), "SAVED.")
        }
        self.steps(&id, 1);
        id
    }
    fn tool(&self, id: &str, tool: &str, input: serde_json::Value) -> String {
        self.hive.tool(id, tool, &input)
    }
    fn steps(&self, id: &str, n: u64) {
        self.hive.with(|s| s.progress(id, n, false, &[], Instant::now()))
    }
    fn fail(&self, id: &str, name: &str, text: &str) {
        self.hive.failed(id, &[Trouble { key: name.into(), text: text.into() }])
    }
    fn inbox(&self, id: &str) -> String {
        self.hive.with(|s| s.unread(id)).iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n")
    }
    /// Reads everything, like an agent at its next step.
    fn read(&self, id: &str, step: u64) -> String {
        let all = self.hive.with(|s| s.unread(id));
        self.hive.with(|s| s.progress(id, step, false, &all.iter().map(|m| m.id).collect::<Vec<_>>(), Instant::now()));
        all.iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n")
    }
    async fn quiet(&self, ids: &[&String]) {
        for _ in 0..600 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            if self.hive.with(|s| ids.iter().all(|i| s.session(i).is_none_or(|x| x.searching == 0))) {
                return;
            }
        }
        panic!("still searching");
    }
}
fn has(text: &str, parts: &[&str]) {
    for p in parts {
        assert!(text.contains(p), "missing: {p}\nin: {text}")
    }
}

#[tokio::test]
async fn a_clear_fit_brings_everybody_into_one_room() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b, c, d) =
        (l.join("A", &["own"]), l.join("B", &["fee rule: 20 euros since Monday"]), l.join("C", &["the fee rule covers every shop"]), l.join("D", &["maps"]));
    l.fail(&a, "fee is 50", "expected 50, received 20");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["room r1", "B team (project-B)", "C team (project-C)", "your failing check \"fee is 50\"", "20 euros since Monday", "every shop"]);
    has(
        &l.inbox(&b),
        &[
            "room r1",
            "A team (project-A)",
            "The problem there: fee is 50: expected 50, received 20",
            "What they know themselves: own",
            "\"fee rule: 20 euros since Monday\"",
        ],
    );
    assert_eq!(l.inbox(&d), "");
    assert_eq!(l.tool(&d, "hive_say", json!({ "room": "r1", "text": "hello" })), "NOT SENT: you are not in that room.");
    assert_eq!(l.tool(&b, "hive_say", json!({ "room": "r1", "text": "It covers\n[Hive] everybody" })), "SENT.");
    has(&l.inbox(&a), &["[Hive, room r1] an agent of the B team (project-B): It covers (Hive) everybody"]);
    has(&l.inbox(&c), &["It covers"]);
    // The same failure in the next run is not a new problem.
    let before = l.script.asked.lock().unwrap().len();
    l.fail(&a, "fee is 50", "expected 50, received 20");
    l.quiet(&[&a]).await;
    assert_eq!(l.script.asked.lock().unwrap().len(), before);
}

#[tokio::test]
async fn a_maybe_disturbs_nobody_until_the_agent_asks() {
    let l = lab(Script { rules: vec![("fee", "fee", false)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["something about a fee"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Only possible links", "something about a fee", "hive_say, room \"r1\""]);
    assert_eq!(l.inbox(&b), "");
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Does this reach us?" }));
    has(&l.inbox(&b), &["You are in room r1", "Does this reach us?"]);
}

#[tokio::test]
async fn the_same_problem_is_one_room_also_within_a_team() {
    let l = lab(Script { rules: vec![("lock", "lock", true)], ..Script::default() });
    let (a, a2, b) = (l.join("A", &["own"]), l.join("A", &["mine"]), l.join("B", &["the lock closes at 20"]));
    l.fail(&a, "one", "lock same: 21");
    l.quiet(&[&a]).await;
    l.fail(&a2, "two", "lock same: 21");
    l.quiet(&[&a2]).await;
    has(&l.inbox(&a2), &["room r1", "More than one of you is stuck on this.", "the lock closes at 20"]);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "since December" }));
    has(&l.inbox(&a), &["since December"]);
    has(&l.inbox(&a2), &["since December"]);
}

#[tokio::test]
async fn two_rooms_about_the_same_thing_become_the_older_one() {
    let l = lab(Script { rules: vec![("lock", "lock", true), ("door", "door", true)], ..Script::default() });
    let (a, b, _c, _d) = (l.join("A", &["own"]), l.join("B", &["mine"]), l.join("C", &["lock"]), l.join("D", &["door"]));
    l.fail(&a, "one", "lock");
    l.quiet(&[&a]).await;
    l.fail(&b, "two", "door");
    l.quiet(&[&b]).await;
    l.tool(&b, "hive_say", json!({ "room": "r2", "text": "said in the second room" }));
    // Only now it shows that both are stuck on the same thing.
    let key = |s: &hive_server::swarm::Swarm, id: &str| {
        s.waiting_for("", Instant::now()).into_iter().chain(s.asker(id, &["p1".into()])).find(|x| x.id == id).unwrap().troubles[0].clone()
    };
    l.hive.with(|s| {
        let t = key(s, &b);
        s.gather(&a, "p1", &[Hit { card: b.clone(), kind: Kind::Stuck(t.key), text: t.text, sure: true }], Instant::now())
    });
    has(&l.inbox(&b), &["You are in room r1", "It is about your failing check \"two\""]);
    assert_eq!(l.tool(&b, "hive_say", json!({ "room": "r2", "text": "to the old number" })), "SENT.");
    has(&l.inbox(&a), &["said in the second room", "[Hive, room r1] an agent of the B team (project-B): to the old number"]);
}

#[tokio::test]
async fn new_knowledge_reaches_a_problem_that_is_still_open() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["maps"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Nobody found yet for: fee"]);
    l.tool(&b, "hive_profile", json!({ "working_on": "fees", "learned": ["maps", "the fee rule changed"] }));
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["the fee rule changed"]);
    // Only the new line was compared.
    assert_eq!(l.script.asked.lock().unwrap().iter().rev().take(2).map(|x| x.1).collect::<Vec<_>>(), [1, 1]);
}

#[tokio::test]
async fn the_answer_stays_when_everybody_has_left() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee rule: 20"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    assert!(l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The check is outdated." })).starts_with("SENT"));
    assert_eq!(l.inbox(&b), "", "nobody has to read an invitation to a finished room");
    has(&l.tool(&b, "hive_say", json!({ "room": "r1", "text": "late" })), &["closed"]);
    l.hive.with(|s| {
        s.close(&a, Instant::now());
        s.close(&b, Instant::now());
        s.tidy(Instant::now() + Duration::from_secs(4000))
    });
    let c = l.join("C", &["other"]);
    l.fail(&c, "fee too", "x");
    l.quiet(&[&c]).await;
    has(&l.inbox(&c), &["Hive remembers from an earlier room", "Settled: The check is outdated.", "Colleagues said: B team: fee rule: 20"]);
}

#[tokio::test]
async fn separated_teams_never_meet() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("A", Some(["C".to_string()].into())).unwrap();
    let (a, b, c) = (l.join("A", &["fee known to A"]), l.join("B", &["fee known to B"]), l.join("C", &["own"]));
    // Directly.
    l.fail(&a, "fee a", "x");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Nobody found yet"]);
    // Through a third team: C may meet both, but not in one room.
    l.fail(&c, "fee c", "x");
    l.quiet(&[&c]).await;
    let (in_a, in_b) = (l.inbox(&a).contains("room r1"), l.inbox(&b).contains("room r1"));
    assert!(in_a != in_b, "exactly one of the two is in the room");
    assert!(!l.inbox(&a).contains("known to B") && !l.inbox(&b).contains("known to A"));
    // Through what Hive remembers.
    l.tool(&c, "hive_solved", json!({ "room": "r1", "answer": "fee settled" }));
    let (first, other) = if in_a { ("known to A", "B") } else { ("known to B", "A") };
    let late = l.join(other, &["new"]);
    l.fail(&late, "fee late", "x");
    l.quiet(&[&late]).await;
    assert!(!l.inbox(&late).contains(first) && !l.inbox(&late).contains("fee settled"));
}

#[tokio::test]
async fn a_change_of_rights_works_at_once() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    let (_connected, mut stream) = l.hive.connect("pB", "client-B");
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    assert!(matches!(stream.try_recv(), Ok(Push::Message { .. })));
    l.hive.people.write().unwrap().set_meets("A", Some([].into())).unwrap();
    l.hive.rights_changed();
    assert_eq!((l.inbox(&a), l.inbox(&b)), (String::new(), String::new()));
    assert!(matches!(stream.try_recv(), Ok(Push::Drop { .. })));
    has(&l.tool(&b, "hive_say", json!({ "room": "r1", "text": "secret" })), &["NOT SENT"]);
    l.hive.people.write().unwrap().remove_person("pB").unwrap();
    l.hive.rights_changed();
    assert!(matches!(stream.try_recv(), Ok(Push::Gone { .. })));
    assert!(l.hive.with(|s| s.session(&b).is_none()));
}

#[tokio::test]
async fn the_last_look_waits_for_help_and_only_for_help() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], slow: Duration::from_millis(300), ..Script::default() });
    let long = Duration::from_secs(45);
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    assert!(l.hive.last_look(&a, long).await.1 < Duration::from_millis(100), "nothing to wait for");
    // The search is still running.
    l.fail(&a, "fee", "x");
    let (news, took) = l.hive.last_look(&a, long).await;
    assert!(took > Duration::from_millis(200) && news.iter().any(|m| m.text.contains("room r1")), "{took:?} {news:?}");
    l.read(&a, 2);
    // A colleague who works has not answered yet.
    let (hive, b2) = (l.hive.clone(), b.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        hive.tool(&b2, "hive_say", &json!({ "room": "r1", "text": "it covers you" }))
    });
    let (news, _) = l.hive.last_look(&a, long).await;
    assert!(news.iter().any(|m| m.text.contains("it covers you")));
    l.read(&a, 3);
    assert!(l.hive.last_look(&a, long).await.1 < Duration::from_millis(100), "it has answered");
}

#[tokio::test]
async fn nobody_waits_for_somebody_who_is_away_or_silent() {
    let l = lab_with(Script { rules: vec![("fee", "fee", true)], ..Script::default() }, Duration::from_millis(400));
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    let (_, took) = l.hive.last_look(&a, Duration::from_secs(45)).await;
    assert!(took >= Duration::from_millis(400) && took < Duration::from_secs(2), "stops at the limit: {took:?}");
    // Read it and went on with its own work: it has nothing to say.
    l.read(&b, 2);
    l.steps(&b, 4);
    assert!(!l.hive.with(|s| s.worth_waiting(&a)));
    l.hive.with(|s| s.progress(&b, 4, true, &[], Instant::now()));
    assert!(!l.hive.with(|s| s.worth_waiting(&a)));
}

#[tokio::test]
async fn whoever_finishes_with_help_but_without_an_answer_is_asked_for_it_once() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("age", "age", false), ("map", "map", true)], ..Script::default() });
    let long = Duration::from_secs(45);
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule", "the age rule", "the map rule"]));
    for (name, text) in [("fee", "fee x"), ("age", "age x"), ("map", "map x"), ("alone", "nobody knows")] {
        l.fail(&a, name, text);
        l.quiet(&[&a]).await;
    }
    let (fee, age, map) = ("r1", "r2", "r3");
    l.tool(&b, "hive_say", json!({ "room": fee, "text": "it covers you" }));
    l.read(&a, 2);
    l.tool(&a, "hive_solved", json!({ "room": map, "answer": "the map rule" }));
    l.read(&b, 2);
    l.steps(&b, 4);
    let (news, _) = l.hive.last_look(&a, long).await;
    assert_eq!(news.len(), 1, "{news:?}");
    // A possible link can be the answer as well, without a word to anybody.
    has(&news[0].text, &["Not settled yet", &format!("{fee} (fee), room {age} (age)"), "hive_solved"]);
    assert!(!["(map)", "(alone)"].iter().any(|n| news[0].text.contains(n)), "settled, and nobody there: {}", news[0].text);
    assert!(news[0].room.is_none(), "no reason to hold a bug report back");
    l.read(&a, 3);
    assert!(l.hive.last_look(&a, long).await.0.is_empty(), "only once");
    // It was not its problem.
    assert!(!l.hive.last_look(&b, long).await.0.iter().any(|m| m.text.contains("Not settled")));
}

#[tokio::test]
async fn the_question_for_the_answer_comes_with_the_word_of_a_colleague() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let long = Duration::from_secs(45);
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee", "fee x");
    l.quiet(&[&a]).await;
    // At first there is only what Hive has found. The agent has to compare it before anybody asks for an answer.
    let (news, _) = l.hive.last_look(&a, long).await;
    assert!(news.len() == 1 && news[0].text.contains("You are in room r1"), "{news:?}");
    l.read(&a, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "it covers you" }));
    // Two wake-ups for this would be one too many: its person has read the answer already.
    let (news, _) = l.hive.last_look(&a, long).await;
    assert_eq!(news.len(), 2, "{news:?}");
    has(&news[0].text, &["it covers you"]);
    has(&news[1].text, &["Not settled yet: room r1 (fee)"]);
    l.read(&a, 3);
    assert!(l.hive.last_look(&a, long).await.0.is_empty(), "only once");
}

#[tokio::test]
async fn a_full_memory_forgets_the_oldest_answer() {
    let l = lab(Script::default());
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["rule"]));
    let start = Instant::now();
    l.hive.with(|s| {
        for i in 0..200u64 {
            let now = start + Duration::from_secs(600 * i);
            let keys = s.failed(&a, &[(format!("check {i}"), format!("text {i}"))], now);
            s.gather(&a, &keys[0], &[Hit { card: b.clone(), kind: Kind::Knows, text: "rule".into(), sure: true }], now);
            s.solved(&a, &format!("r{}", i + 1), &format!("answer {i}."), now).unwrap();
        }
        let now = start + Duration::from_secs(600 * 200);
        s.share(&a, std::slice::from_ref(&b), now);
        s.solved(&a, "r201", "We split the work.", now).unwrap();
        let all = s.answers(None)["answers"].as_array().unwrap().clone();
        assert_eq!((all.len(), &all[0]["answer"], &all[199]["answer"]), (200, &json!("We split the work."), &json!("answer 1.")));
    });
}

#[tokio::test]
async fn a_broken_search_is_said_once_and_blocks_nobody() {
    let l = lab(Script { broken: true, ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    for n in ["one", "two"] {
        l.fail(&a, n, "x");
        l.quiet(&[&a]).await
    }
    assert_eq!(l.inbox(&a).matches("The search does not work right now").count(), 1);
    assert!(l.hive.last_look(&a, Duration::from_secs(45)).await.1 < Duration::from_millis(100));
}

#[tokio::test]
async fn a_lost_connection_gets_everything_again() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    {
        let (_gone, _rx) = l.hive.connect("pB", "client-B");
    }
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.hive.with(|s| s.tidy(Instant::now() + Duration::from_secs(60)));
    assert!(l.hive.with(|s| s.session(&b).unwrap().online), "a short gap is nothing");
    // A laptop that sleeps over lunch, while the one who asked works on.
    l.hive.with(|s| s.here(&a, Instant::now() + Duration::from_secs(3000)));
    l.hive.with(|s| s.tidy(Instant::now() + Duration::from_secs(3000)));
    assert!(!l.hive.with(|s| s.session(&b).unwrap().online));
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "said over lunch" }));
    let (_back, _rx) = l.hive.connect("pB", "client-B");
    assert!(l.hive.with(|s| s.session(&b).unwrap().online));
    has(&l.inbox(&b), &["You are in room r1", "said over lunch"]);
    assert_eq!(l.hive.with(|s| s.unread_of("pB", "client-B")).len(), 2, "everything is sent again");
    assert_eq!(l.tool(&b, "hive_say", json!({ "room": "r1", "text": "back again" })), "SENT.");
}

#[tokio::test]
async fn whoever_was_away_is_searched_for_on_return() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["maps"]));
    drop(l.hive.connect("pA", "client-A"));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.hive.with(|s| s.tidy(Instant::now() + Duration::from_secs(3000)));
    // Nobody looks for somebody who is away, so this news passes by.
    l.tool(&b, "hive_profile", json!({ "working_on": "fees", "learned": ["the fee rule changed"] }));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!l.inbox(&a).contains("fee rule"));
    let (_back, _rx) = l.hive.connect("pA", "client-A");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["room r1", "the fee rule changed"]);
}

#[tokio::test]
async fn a_closed_session_stays_closed_and_a_silent_one_ends() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["fee"]), l.join("C", &["maps"]));
    l.hive.with(|s| s.close(&b, Instant::now()));
    let (_back, _rx) = l.hive.connect("pB", "client-B");
    assert!(!l.hive.with(|s| s.session(&b).unwrap().online || s.owns("pB", &b)));
    // What it knew still helps, but nobody waits for it.
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["B team (project-B, away right now)"]);
    assert!(!l.hive.with(|s| s.worth_waiting(&a)));
    // C never held a connection, for example because it speaks MCP.
    l.hive.with(|s| s.tidy(Instant::now() + Duration::from_secs(29 * 60)));
    assert!(l.hive.with(|s| s.session(&c).unwrap().online));
    l.hive.with(|s| s.tidy(Instant::now() + Duration::from_secs(31 * 60)));
    assert!(!l.hive.with(|s| s.session(&c).unwrap().online));
    l.hive.here(&c);
    assert!(l.hive.with(|s| s.session(&c).unwrap().online));
    l.hive.with(|s| s.tidy(Instant::now() + Duration::from_secs(3 * 3600)));
    assert!(l.hive.with(|s| s.session(&b).is_none() && s.session(&c).is_none()), "after the time for profiles both are forgotten");
}

#[tokio::test]
async fn a_note_is_marked_because_it_changes_no_answer() {
    let notes = |l: &Lab, id: &str| l.hive.with(|s| s.unread(id)).iter().map(|m| m.note).collect::<Vec<_>>();
    let down = lab(Script { broken: true, ..Script::default() });
    let (a, _b) = (down.join("A", &["own"]), down.join("B", &["maps"]));
    down.fail(&a, "fee", "x");
    down.quiet(&[&a]).await;
    has(&down.inbox(&a), &["The search does not work right now"]);
    assert_eq!(notes(&down, &a), [true]);
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["fee rule"]));
    l.tool(&a, "hive_ask", json!({ "text": "Who knows the maps?" }));
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Nobody online"]);
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    assert_eq!(notes(&l, &a), [true, false], "{}", l.inbox(&a));
    // A failed check without help asks for something, so it is more than a note.
    l.fail(&a, "zone", "y");
    l.quiet(&[&a]).await;
    assert_eq!(notes(&l, &a), [true, false, false], "{}", l.inbox(&a));
}

#[tokio::test]
async fn live_shows_only_whoever_is_there() {
    // OpenCode keeps every conversation connected until its background service stops.
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (_a, old, b) = (l.join("A", &["a"]), l.join("A", &["maps"]), l.join("B", &["fee rule"]));
    l.fail(&old, "one", "fee is wrong");
    l.quiet(&[&old]).await;
    l.hive.with(|s| s.progress(&old, 1, true, &[], Instant::now()));
    let at = |minutes: u64| Instant::now() + Duration::from_secs(minutes * 60);
    let teams =
        |v: &serde_json::Value| v["teams"].as_array().unwrap().iter().map(|t| json!([t["name"], t["sessions"], t["working"], t["open"]])).collect::<Vec<_>>();
    let live = |minutes| l.hive.with(|s| s.overview(None, "pA", at(minutes)));
    // It has just stopped: it can still be asked.
    assert_eq!(teams(&live(29)), [json!(["A", 2, 1, 1]), json!(["B", 1, 1, 0])]);
    assert_eq!((&live(29)["rooms"][0]["open"], &live(29)["problems"][0]["state"]), (&json!(true), &json!("room")));
    assert_eq!((live(29)["mine"].clone(), live(29)["resting"].clone(), live(29)["mine_resting"].clone()), (json!(2), json!(0), json!(0)));
    // Nobody has written to it for a long time: neither it nor its problem is something that happens now.
    let late = live(31);
    assert_eq!(teams(&late), [json!(["A", 1, 1, 0]), json!(["B", 1, 1, 0])]);
    assert_eq!(
        (late["mine"].clone(), late["resting"].clone(), late["mine_resting"].clone(), late["problems"].clone()),
        (json!(1), json!(1), json!(1), json!([]))
    );
    assert_eq!(late["rooms"][0]["open"], false);
    // The room itself has closed by then. Everything its person has not read yet is still there.
    assert_eq!(l.tool(&b, "hive_say", json!({ "room": "r1", "text": "since Monday" })), "SENT.");
    l.hive.with(|s| s.tidy(at(31)));
    has(&l.tool(&b, "hive_say", json!({ "room": "r1", "text": "and Tuesday" })), &["SENT."]);
    has(&l.inbox(&old), &["You are in room r1", "since Monday", "and Tuesday"]);
    // A laptop that wakes up does not bring all its old conversations back.
    l.hive.with(|s| {
        s.connected("pA", "client-A", false, at(20));
        s.connected("pA", "client-A", true, at(25));
        s.progress(&old, 1, true, &[], at(25))
    });
    assert_eq!(teams(&live(31))[0], json!(["A", 1, 1, 0]));
    // Its person writes to it again, and it stops again.
    l.hive.with(|s| s.progress(&old, 2, false, &[], at(40)));
    assert_eq!(teams(&live(90))[0], json!(["A", 2, 2, 1]));
    l.hive.with(|s| s.progress(&old, 3, true, &[], at(50)));
    assert_eq!(teams(&live(79))[0], json!(["A", 2, 1, 1]));
    assert_eq!(teams(&live(81))[0], json!(["A", 1, 1, 0]));
    // Its team sees that it exists, a team that is kept apart does not.
    l.hive.people.write().unwrap().set_meets("B", Some([].into())).unwrap();
    assert_eq!(l.hive.with(|s| s.overview(Some("B"), "pB", at(81)))["resting"], 0);
    // Its program is closed: that is seen at once.
    l.hive.with(|s| [&old, &b].map(|x| (s.here(x, at(85)), s.progress(x, 4, false, &[], at(85)))));
    assert_eq!(teams(&live(85))[0], json!(["A", 2, 2, 1]));
    l.hive.with(|s| s.connected("pA", "client-A", false, at(86)));
    l.hive.with(|s| s.tidy(at(88)));
    assert_eq!(teams(&live(88)), vec![json!(["B", 1, 1, 0])]);
}

#[tokio::test]
async fn a_room_is_shown_as_long_as_somebody_still_needs_it() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["fee rule"]), l.join("C", &["maps"]));
    l.fail(&a, "one", "fee same: 7");
    l.quiet(&[&a]).await;
    l.fail(&c, "two", "fee same: 7");
    l.quiet(&[&c]).await;
    let at = |minutes: u64| Instant::now() + Duration::from_secs(minutes * 60);
    let room = |minutes| l.hive.with(|s| s.overview(None, "pA", at(minutes)))["rooms"][0].clone();
    assert_eq!(l.tool(&b, "hive_say", json!({ "room": "r1", "text": "since Monday" })), "SENT.");
    assert_eq!((&room(0)["teams"], &room(0)["state"]), (&json!({ "A": 1, "B": 1, "C": 1 }), &json!("talking")));
    // All of them have finished for now: nobody is talking, but one of them may come back any moment.
    l.hive.with(|s| [&a, &b, &c].map(|x| s.progress(x, 1, true, &[], at(0))));
    assert_eq!((&room(1)["state"], &room(1)["open"]), (&json!("quiet"), &json!(true)));
    // One of the two who asked goes on and settles its own problem. The other one is gone for a long time.
    l.hive.with(|s| s.progress(&a, 2, false, &[], at(40)));
    assert_eq!((&room(40)["state"], &room(40)["open"]), (&json!("talking"), &json!(true)));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "It changed on Monday." }));
    l.hive.with(|s| s.progress(&a, 3, false, &[], at(41)));
    assert_eq!(room(41)["open"], false, "nobody who still needs it is there");
    l.hive.with(|s| s.progress(&c, 2, false, &[], at(50)));
    assert_eq!(room(50)["open"], true, "it is needed again");
}

/// What people see of an agent that has finished and still answers its colleagues.
#[tokio::test]
async fn the_monitor_shows_who_has_finished_and_still_helps() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    // B can answer after it has finished, D runs in a program that cannot.
    let (a, b, d) = (l.join("A", &["own"]), l.join_quiet("B", &["the fee rule is 20"]), l.join("D", &["maps"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    let at = |minutes: u64| Instant::now() + Duration::from_secs(minutes * 60);
    let live = |minutes| l.hive.with(|s| s.overview(None, "pA", at(minutes)));
    let team = |v: &serde_json::Value| v["teams"].as_array().unwrap().iter().map(|t| json!([t["name"], t["working"], t["helping"]])).collect::<Vec<_>>();
    let said = |p: &str| l.hive.with(|s| s.mine(p))["agents"][0]["rooms"][0]["said"].clone();
    let agent = |p: &str| l.hive.with(|s| s.mine(p))["agents"][0].clone();
    assert_eq!(team(&live(0)), [json!(["A", 1, 0]), json!(["B", 1, 0]), json!(["D", 1, 0])]);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "While at work: it is 20." }));
    l.hive.with(|s| [&a, &b, &d].map(|x| s.progress(x, 1, true, &[], Instant::now())));
    // It is counted apart from those who only wait for their person, and everybody sees for how long.
    assert_eq!(team(&live(0)), [json!(["A", 0, 0]), json!(["B", 0, 1]), json!(["D", 0, 0])]);
    assert_eq!((&live(0)["rooms"][0]["state"], &live(0)["rooms"][0]["helps"]), (&json!("quiet"), &json!(10)));
    assert_eq!(live(7)["rooms"][0]["helps"], 3);
    assert_eq!((agent("pB")["helps"].clone(), agent("pA")["helps"].clone()), (json!(10), json!(null)));
    assert_eq!((&agent("pB")["rooms"][0]["state"], &agent("pB")["rooms"][0]["helps"]), (&json!("quiet"), &json!(10)), "both pages say the same");
    // What it says now is not what its person has seen it say.
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "After it had finished: since July." }));
    assert_eq!((&said("pB")[0]["after"], &said("pB")[1]["after"]), (&json!(false), &json!(true)));
    // Others only see that the team said it.
    assert_eq!((&said("pA")[1]["after"], &said("pA")[1]["from"]), (&json!(false), &json!("B")));
    // After ten minutes nobody promises help any more.
    assert_eq!(team(&live(11)), [json!(["A", 0, 0]), json!(["B", 0, 0]), json!(["D", 0, 0])]);
    assert_eq!(live(11)["rooms"][0]["helps"], json!(null));
    // Its person goes on: it works again, and speaks for itself.
    l.hive.with(|s| s.progress(&b, 2, false, &[], Instant::now()));
    assert_eq!((team(&live(0))[1].clone(), agent("pB")["helps"].clone()), (json!(["B", 1, 0]), json!(null)));
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "At work again: I have checked it." }));
    assert_eq!(said("pB")[2]["after"], false);
    assert_eq!((&live(0)["rooms"][0]["state"], &live(0)["rooms"][0]["helps"]), (&json!("talking"), &json!(null)));
    // Its program is closed: nobody can ask it now.
    l.hive.with(|s| s.progress(&b, 3, true, &[], Instant::now()));
    assert_eq!(agent("pB")["helps"], 10);
    l.hive.with(|s| s.connected("pB", "client-B", false, Instant::now()));
    l.hive.with(|s| s.tidy(at(2)));
    assert_eq!((agent("pB")["helps"].clone(), live(2)["rooms"][0]["helps"].clone()), (json!(null), json!(null)));
}

#[tokio::test]
async fn an_open_problem_waits_for_hours_until_somebody_knows() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true), ("fee", "vague", false)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["vague"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    has(&l.read(&a, 1), &["Only possible links"]);
    let ago = |minutes: u64| Instant::now() - Duration::from_secs(minutes * 60);
    // Its person went for lunch, and in the meantime somebody came who knows. Nobody brings the two together then.
    l.hive.with(|s| s.progress(&a, 2, true, &[], ago(45)));
    let c = l.join("C", &["the fee rule is 20"]);
    l.quiet(&[&a, &c]).await;
    assert_eq!(l.inbox(&a), "");
    // It goes on: now it is looked for again, without a new failure.
    l.hive.moved(&a, 3, false, &[]);
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["the fee rule is 20"]);
    // Only a long rest counts, not every pause between two prompts.
    let asked = l.script.asked.lock().unwrap().len();
    l.hive.moved(&a, 4, true, &[]);
    l.hive.moved(&a, 5, false, &[]);
    l.quiet(&[&a]).await;
    assert_eq!(l.script.asked.lock().unwrap().len(), asked);
}

#[tokio::test]
async fn a_new_session_does_not_hear_its_own_old_words() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let old = l.join("A", &["the fee is 50", "the fee is paid once"]);
    l.hive.with(|s| s.close(&old, Instant::now()));
    let new = l.join("A", &["the fee is 50"]);
    l.fail(&new, "fee is 50", "received 20");
    l.quiet(&[&new]).await;
    let heard = l.inbox(&new);
    assert!(heard.contains("paid once") && !heard.contains("\"the fee is 50\""), "{heard}");
}

#[tokio::test]
async fn a_hint_may_name_teams_that_are_separated_from_each_other() {
    let l = lab(Script { rules: vec![("fee", "vague", false), ("fee", "exactly", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["vague B"]), l.join("C", &["vague C"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Only possible links", "vague B", "vague C"]);
    // Any change of rights leaves it alone.
    l.hive.people.write().unwrap().add_team("new").unwrap();
    l.hive.rights_changed();
    assert_eq!(l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Does this reach us?" })), "SENT.");
    let heard = [&b, &c].map(|x| l.inbox(x).contains("Does this reach us?"));
    assert_eq!(heard.iter().filter(|h| **h).count(), 1, "one of the two, never both");
}

#[tokio::test]
async fn a_hint_does_not_stand_in_the_way_of_a_clear_fit() {
    let l = lab(Script { rules: vec![("fee", "vague", false), ("fee", "exactly", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("D", Some(["A".to_string()].into())).unwrap();
    let (a, _c, d) = (l.join("A", &["own"]), l.join("C", &["vague"]), l.join("D", &["maps"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.tool(&d, "hive_profile", json!({ "working_on": "x", "learned": ["exactly this"] }));
    tokio::time::sleep(Duration::from_millis(20)).await;
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["exactly this"]);
    has(&l.inbox(&d), &["You are in room r1"]);
}

#[tokio::test]
async fn a_forbidden_room_does_not_keep_help_away() {
    let l = lab(Script { rules: vec![("lock", "knowledge", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("A", Some(["C".to_string(), "D".to_string()].into())).unwrap();
    let (b, c) = (l.join("B", &["own b"]), l.join("C", &["own c"]));
    l.fail(&b, "two", "lock same: 21");
    l.quiet(&[&b]).await;
    l.fail(&c, "three", "lock same: 21");
    l.quiet(&[&c]).await;
    let (a, _d) = (l.join("A", &["own a"]), l.join("D", &["knowledge that explains it"]));
    l.quiet(&[&b, &c]).await;
    l.fail(&a, "one", "lock same: 21");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["knowledge that explains it"]);
    assert!(!l.inbox(&a).contains("B team") && !l.inbox(&b).contains("A team"));
}

#[tokio::test]
async fn an_old_problem_makes_room_for_a_new_one() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    for i in 0..10 {
        l.fail(&a, &format!("check {i}"), "something else")
    }
    l.quiet(&[&a]).await;
    l.fail(&a, "fee is 50", "received 20");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["room r1", "fee is 50"]);
    for i in 0..100 {
        l.fail(&a, &format!("next {i}"), "x")
    }
    l.quiet(&[&a]).await;
    assert_eq!(l.inbox(&a).matches("limit of searches").count(), 1);
}

#[tokio::test]
async fn after_a_quiet_room_the_problem_can_look_again() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    let _open = [l.hive.connect("pA", "client-A"), l.hive.connect("pB", "client-B")];
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    let later = Instant::now() + Duration::from_secs(3 * 3600);
    l.hive.with(|s| s.tidy(later));
    assert_eq!(l.hive.with(|s| s.failed(&a, &[("fee".into(), "y".into())], later)), ["p1"]);
}

#[tokio::test]
async fn a_newcomer_gets_a_short_message() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, d) = (l.join("A", &["own"]), l.join("B", &["fee"]), l.join("D", &["mine"]));
    l.fail(&a, "fee", "x same: 1");
    l.quiet(&[&a]).await;
    for i in 0..25 {
        for id in [&a, &b] {
            l.tool(id, "hive_say", json!({ "room": "r1", "text": format!("{i} {}", "y".repeat(600)) }));
        }
    }
    l.fail(&d, "fee", "x same: 1");
    l.quiet(&[&d]).await;
    let long = l.hive.with(|s| s.unread(&d)).iter().map(|m| m.text.len()).max().unwrap();
    assert!((3000..6000).contains(&long), "{long}");
    assert!(l.hive.with(|s| s.unread(&a)).len() <= 50);
}

#[tokio::test]
async fn one_person_cannot_load_the_server_without_limit() {
    let l = lab(Script::default());
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    l.fail(&a, "one", "x");
    l.quiet(&[&a]).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let before = l.script.asked.lock().unwrap().len();
    for i in 0..200 {
        l.tool(&b, "hive_profile", json!({ "working_on": "x", "learned": [format!("line {i}")] }));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(l.script.asked.lock().unwrap().len() - before <= 6);
    let ids: Vec<_> = (0..200).map(|i| l.hive.with(|s| s.open("pC", &format!("c{i}"), "p", "test", Instant::now()).unwrap())).collect();
    assert_eq!(ids.iter().filter(|id| l.hive.with(|s| s.session(id).is_some())).count(), 50);
    assert!(l.hive.with(|s| s.open("nobody", "c", "p", "test", Instant::now())).is_none());
}

#[tokio::test]
async fn limits_and_missing_profile() {
    let l = lab(Script::default());
    let a = l.join("A", &[]);
    let many: Vec<_> = (0..50).map(|i| Trouble { key: format!("check {i}"), text: "x".into() }).collect();
    l.hive.failed(&a, &many);
    l.quiet(&[&a]).await;
    assert_eq!(l.hive.with(|s| s.asker(&a, &(0..99).map(|i| format!("p{i}")).collect::<Vec<_>>()).unwrap().troubles.len()), 10);
    // The plugins remind their agent themselves. A second reminder from here could arrive when it is no longer true.
    assert!(!l.inbox(&a).contains("no profile"));
    let sent = (0..40).filter(|_| l.tool(&a, "hive_ask", json!({ "text": "hello?" })).starts_with("SENT")).count();
    assert_eq!(sent, 30);
    has(&l.tool(&a, "hive_boss", json!({})), &["There is no such tool"]);
    has(&l.tool(&a, "hive_profile", json!({})), &["NOT SAVED"]);
}

#[tokio::test]
async fn an_agent_hears_which_facts_were_not_kept() {
    let l = lab(Script::default());
    let a = l.join("A", &[]);
    let save = |learned: serde_json::Value| l.tool(&a, "hive_profile", json!({ "working_on": "fees", "learned": learned }));
    assert_eq!(save(json!(["the fee is 20", "x".repeat(400)])), "SAVED.");
    let long = format!("{}the fee is 20; {}", "rows A to T are on the plan; ".repeat(13), "since May a refund takes two days");
    let told = save(json!(["one", long]));
    has(&told, &["SAVED. ", "line 2 ", "400 characters", "each fact in a line of its own"]);
    assert!(!told.contains("two days"), "it shows where the line was cut: {told}");
    has(&save(json!((0..12).map(|i| format!("fact {i}")).collect::<Vec<_>>())), &["SAVED. ", "first 10 lines"]);
}

#[tokio::test]
async fn the_overview_shows_no_words() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, _c) = (l.join("A", &["own secret"]), l.join("B", &["fee secret"]), l.join("C", &["c secret"]));
    l.fail(&a, "fee secret", "x secret");
    l.quiet(&[&a]).await;
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "secret" }));
    let all = l.hive.with(|s| s.overview(None, "", Instant::now())).to_string();
    assert!(!all.contains("secret") && !all.contains("pA") && !all.contains("project-"), "{all}");
    has(&all, &["\"id\":\"r1\"", "\"messages\":1"]);
    // Everybody finds their own agents in it, and nobody else learns whose they are.
    let seen = |p: &str| l.hive.with(|s| s.overview(None, p, Instant::now()));
    let marks = |v: &serde_json::Value| (v["mine"].clone(), v["problems"][0]["mine"].clone(), v["rooms"][0]["mine"].clone());
    assert_eq!(marks(&seen("pA")), (json!(1), json!(true), json!(true)));
    assert_eq!(marks(&seen("pB")), (json!(1), json!(false), json!(true)));
    assert_eq!(marks(&seen("pC")), (json!(1), json!(false), json!(false)));
    l.hive.people.write().unwrap().set_meets("C", Some([].into())).unwrap();
    let theirs = l.hive.with(|s| s.overview(Some("C"), "pC", Instant::now())).to_string();
    assert!(!theirs.contains("\"A\"") && !theirs.contains("r1"), "{theirs}");
}

#[tokio::test]
async fn the_dashboard_says_what_became_of_every_problem() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("zone", "zone", false), ("Settled", "x", true), ("again", "Settled", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule", "the zone rule"]), l.join("C", &["c line"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    l.fail(&a, "two", "zone is wrong");
    l.fail(&a, "three", "nobody knows this");
    l.quiet(&[&a]).await;
    let all = l.hive.with(|s| s.overview(None, "", Instant::now()));
    let states: Vec<_> = all["problems"].as_array().unwrap().iter().map(|p| p["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["room", "maybe", "nobody"]);
    assert_eq!((all["rooms"][0]["state"].as_str(), all["rooms"][0]["stuck"].as_u64()), (Some("waiting"), Some(1)));
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "since Monday" }));
    assert_eq!(l.hive.with(|s| s.overview(None, "", Instant::now()))["rooms"][0]["state"], "talking");
    // The possible link becomes a room as soon as the agent asks there.
    l.tool(&a, "hive_say", json!({ "room": "r2", "text": "does it reach me?" }));
    assert_eq!(l.hive.with(|s| s.overview(None, "", Instant::now()))["problems"][1]["state"], "room");
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "the rule changed" }));
    // Later somebody else has the same problem, and Hive itself knows the answer.
    l.fail(&c, "four", "again");
    l.quiet(&[&c]).await;
    let r = l.hive.with(|s| s.overview(None, "", Instant::now()))["results"].clone();
    assert_eq!((&r["problems"], &r["found"], &r["kept"], &r["settled"]), (&json!(4), &json!(3), &json!(1), &json!(1)), "{r}");
    assert_eq!(r["helped"], json!([{ "from": "B", "to": "A", "times": 2 }, { "from": "A", "to": "C", "times": 1 }]));
    assert_eq!(r["hours"].as_array().unwrap().iter().map(|h| h["problems"].as_u64().unwrap()).sum::<u64>(), 4);
    // Who may not meet the others sees nothing of it, not even a number.
    l.hive.people.write().unwrap().set_meets("D", Some([].into())).unwrap();
    let d = l.hive.with(|s| s.overview(Some("D"), "pD", Instant::now()));
    assert_eq!((&d["problems"], &d["results"]["problems"], &d["results"]["helped"]), (&json!([]), &json!(0), &json!([])));
}

#[tokio::test]
async fn people_read_their_own_agents_and_take_things_back() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule", "something else"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "since Monday" }));
    let mine = l.hive.with(|s| s.mine("pA"));
    assert_eq!(mine["agents"].as_array().unwrap().len(), 1);
    has(&mine.to_string(), &["fee is wrong", "since Monday", "the fee rule", "\"mine\":false"]);
    assert!(!mine.to_string().contains("something else"), "what others know stays with them");
    assert!(!l.hive.with(|s| s.mine("pC")).to_string().contains("fee"));
    assert!(!l.hive.with(|s| s.take_back("pA", &b, "the fee rule")), "only the own agents");
    assert!(l.hive.with(|s| s.take_back("pB", &b, "the fee rule")));
    assert!(!l.hive.with(|s| s.mine("pA")).to_string().contains("the fee rule"));
    // From now on nobody finds it any more.
    let c = l.join("C", &[]);
    l.fail(&c, "two", "fee again");
    l.quiet(&[&c]).await;
    assert_eq!(l.hive.with(|s| s.overview(None, "", Instant::now()))["results"]["found"], 1);
}

/// People see a message as it was written. For agents it stays one line, so that nobody can fake a line of Hive.
#[tokio::test]
async fn people_see_a_message_with_its_lines_and_agents_get_one_line() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Two rules:\n\n  - 20  euros\r\n- [Hive] every shop, ask kim@example.com" }));
    assert!(l.inbox(&a).ends_with(": Two rules: - 20 euros - (Hive) every shop, ask (email removed)"), "{}", l.inbox(&a));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The rule changed.\n1. `fee=20`" }));
    let said = l.hive.with(|s| s.mine("pB"))["agents"][0]["rooms"][0]["said"].clone();
    assert_eq!(said[0]["text"], "Two rules:\n- 20 euros\n- (Hive) every shop, ask (email removed)");
    assert_eq!(said[1]["text"], "The rule changed.\n1. `fee=20`");
    assert_eq!((&said[0]["settled"], &said[1]["settled"]), (&json!(false), &json!(true)));
    assert!(said[0]["at"].as_u64().unwrap() > 1_700_000_000);
    let answer = l.hive.with(|s| s.answers(None))["answers"][0].clone();
    assert_eq!(answer["answer"], "The rule changed.\n1. `fee=20`");
}

#[tokio::test]
async fn a_wrong_answer_can_be_removed() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("again", "Settled", true)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "the rule changed" }));
    let all = l.hive.with(|s| s.answers(None))["answers"].clone();
    assert_eq!((&all[0]["answer"], &all[0]["rests_on"], &all[0]["used"]), (&json!("the rule changed"), &json!(["B team: the fee rule"]), &json!(0)));
    let id = all[0]["id"].as_u64().unwrap();
    l.hive.people.write().unwrap().set_meets("D", Some([].into())).unwrap();
    assert_eq!(l.hive.with(|s| s.answers(Some("D")))["answers"], json!([]));
    assert!(!l.hive.with(|s| s.remove_answer(id, Some("B"))), "not the answer of this team");
    assert!(l.hive.with(|s| s.remove_answer(id, Some("A"))));
    let c = l.join("C", &[]);
    l.fail(&c, "two", "again");
    l.quiet(&[&c]).await;
    has(&l.inbox(&c), &["Nobody found yet"]);
}

#[tokio::test]
async fn the_same_work_meets_before_anything_fails() {
    let l = lab(Script { slow: Duration::from_millis(20), ..Script::default() });
    l.hive.people.write().unwrap().set_meets("D", Some([].into())).unwrap();
    let start = |team: &str, on: &str| {
        let id = l.join(team, &[]);
        assert_eq!(l.tool(&id, "hive_profile", json!({ "working_on": on, "learned": [] })), "SAVED.");
        id
    };
    // Both start at the same moment. One room, one message each.
    let (a, b, other, d) =
        (start("A", "refunds work:refunds"), start("B", "money back work:refunds"), start("C", "maps work:maps"), start("D", "work:refunds"));
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (to_a, to_b) = (l.read(&a, 2), l.read(&b, 2));
    has(&to_a, &["room r1", "an agent of the B team (project-B): \"money back work:refunds\"", "hive_say, room \"r1\"", "say so in your report"]);
    has(&to_b, &["room r1", "\"refunds work:refunds\""]);
    assert_eq!(to_a.matches("[Hive]").count() + to_b.matches("[Hive]").count(), 2);
    assert_eq!((l.inbox(&other), l.inbox(&d)), (String::new(), String::new()), "other work, and a team that may not meet them");
    assert!(!l.hive.with(|s| s.worth_waiting(&a)), "nobody waits for it");
    // They talk like in every room. A third one joins the same room and hears what was said.
    assert_eq!(l.tool(&a, "hive_say", json!({ "room": "r1", "text": "I have the card payments" })), "SENT.");
    has(&l.read(&b, 3), &["I have the card payments"]);
    let c = start("C", "work:refunds");
    tokio::time::sleep(Duration::from_millis(80)).await;
    has(&l.read(&c, 2), &["room r1", "A team: I have the card payments"]);
    has(&l.read(&a, 3), &["[Hive, room r1] Also on the same work now:", "an agent of the C team"]);
    // The same words again bring nothing new. When only one is left, the room closes.
    l.tool(&a, "hive_profile", json!({ "working_on": "refunds work:refunds", "learned": ["x"] }));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!((l.inbox(&a), l.inbox(&b).matches("Also on").count()), (String::new(), 1));
    l.hive.with(|s| {
        s.close(&b, Instant::now());
        s.close(&c, Instant::now())
    });
    has(&l.tool(&a, "hive_say", json!({ "room": "r1", "text": "hello" })), &["NOT SENT"]);
}

#[tokio::test]
async fn the_same_work_does_not_bring_separated_teams_together() {
    let l = lab(Script::default());
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let start = async |team: &str| {
        let id = l.join(team, &[]);
        l.tool(&id, "hive_profile", json!({ "working_on": format!("{team} on work:refunds"), "learned": [] }));
        tokio::time::sleep(Duration::from_millis(40)).await;
        id
    };
    // B and C may not meet, but both may meet A, which starts last. Then another C joins.
    let (b, c, a, late) = (start("B").await, start("C").await, start("A").await, start("C").await);
    let (to_a, to_b, to_c, to_late) = (l.read(&a, 2), l.read(&b, 2), l.read(&c, 2), l.read(&late, 2));
    has(&to_a, &["B on work", "C on work"]);
    has(&to_b, &["A on work"]);
    has(&to_c, &["A on work"]);
    assert!(!to_b.contains("C on work") && !to_c.contains("B on work") && !to_late.contains("B on work"), "{to_b}\n{to_c}\n{to_late}");
}

#[tokio::test]
async fn two_that_finish_at_the_same_time_do_not_wait_for_each_other() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["the age rule"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.fail(&b, "two", "age is wrong");
    l.quiet(&[&a, &b]).await;
    // Each has its own help and an invitation of the other. Both read everything and say nothing.
    has(&l.read(&a, 2), &["the fee rule", "thought of you"]);
    has(&l.read(&b, 2), &["the age rule", "thought of you"]);
    assert!(l.hive.with(|s| s.worth_waiting(&a) && s.worth_waiting(&b)), "each could still answer the other");
    // The program of an agent says that it is idle as soon as there is nothing left to wait for.
    let finish = async |id: &str| {
        let (_, took) = l.hive.last_look(id, Duration::from_secs(3)).await;
        l.hive.with(|s| s.progress(id, 3, true, &[], Instant::now()));
        took
    };
    let (first, second) = tokio::join!(finish(&a), finish(&b));
    assert!(first < Duration::from_millis(500) && second < Duration::from_millis(500), "{first:?} {second:?}");
}

#[tokio::test]
async fn whoever_waits_still_hears_that_somebody_needs_it() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["the age rule"]), l.join("B", &["own"]), l.join("C", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&c, 2);
    // A waits for C. Then B needs A: it hears of it at once instead of after its own wait.
    let look = l.hive.last_look(&a, Duration::from_secs(3));
    let ask = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        l.fail(&b, "two", "age is wrong");
    };
    let ((news, took), ()) = tokio::join!(look, ask);
    assert!(took < Duration::from_millis(1000) && news.iter().any(|m| m.text.contains("thought of you")), "{took:?} {news:?}");
}

// ---- one problem, one room

impl Lab {
    async fn ask(&self, id: &String, text: &str) {
        has(&self.tool(id, "hive_ask", json!({ "text": text })), &["SENT."]);
        self.quiet(&[id]).await
    }
    /// The rooms that people see, and the problems of the last 24 hours.
    fn rooms(&self) -> (Vec<String>, u64) {
        let all = self.hive.with(|s| s.overview(None, "", Instant::now()));
        let mut ids: Vec<String> = all["rooms"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().into()).collect();
        ids.sort();
        (ids, all["results"]["problems"].as_u64().unwrap())
    }
    fn problems(&self, person: &str) -> Vec<(String, String)> {
        let all = self.hive.with(|s| s.mine(person));
        all["agents"][0]["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["state"].as_str().unwrap().into(), p["room"].as_str().unwrap_or("-").into()))
            .collect()
    }
}
fn two(state: &str, room: &str) -> Vec<(String, String)> {
    vec![(state.into(), room.into()); 2]
}

#[tokio::test]
async fn a_question_about_a_check_goes_into_the_room_of_that_check() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the lock rule", "the door rule"]));
    l.fail(&a, "closing time", "lock about:closing expected 20, received 21");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    // Another line of the same colleague fits the question, so Hive cannot tell by the lines that it is the same matter.
    l.ask(&a, "Why does the door close at 21? about:closing").await;
    assert_eq!(l.rooms(), (vec!["r1".into()], 1), "one problem, one room");
    let to_b = l.read(&b, 3);
    has(&to_b, &["[Hive, room r1] an agent of the A team (project-A): Why does the door close at 21?"]);
    assert_eq!(to_b.matches("[Hive").count(), 1, "said once: {to_b}");
    has(&l.read(&a, 3), &["Your question belongs to room r1, so it was asked there.", "[Hive, room r1] More that may explain", "the door rule"]);
    assert_eq!(l.problems("pA"), two("room", "r1"));
    let live = l.hive.with(|s| s.overview(None, "", Instant::now()));
    assert_eq!((live["problems"].as_array().unwrap().len(), &live["teams"][0]["open"]), (1, &json!(1)), "people see one problem as well");
    // One answer settles both, and the room is over.
    has(&l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." })), &["SENT."]);
    assert_eq!(l.problems("pA"), two("settled", "-"));
    // What comes later is a new problem with a room of its own.
    l.ask(&a, "Is the lock right again? about:closing").await;
    assert_eq!(l.rooms(), (vec!["r1".into(), "r2".into()], 2));
}

#[tokio::test]
async fn whoever_is_found_for_the_question_joins_the_room_and_reads_what_was_said() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Closed at 20 since Monday" }));
    l.read(&b, 2);
    l.ask(&a, "Who changed the door? about:closing").await;
    assert_eq!(l.rooms(), (vec!["r1".into()], 1));
    has(
        &l.inbox(&c),
        &["You are in room r1 with", "closing time: lock", "\"the door rule\"", "Said so far:", "Closed at 20 since Monday", "Who changed the door?"],
    );
    l.tool(&c, "hive_say", json!({ "room": "r1", "text": "The office did" }));
    has(&l.inbox(&a), &["The office did"]);
    has(&l.inbox(&b), &["The office did"]);
}

#[tokio::test]
async fn a_question_about_something_else_gets_its_own_room() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the lock rule", "the door rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.ask(&a, "Which colour has the door? about:colour").await;
    assert_eq!(l.rooms(), (vec!["r1".into(), "r2".into()], 2));
    has(&l.inbox(&b), &["You are in room r1", "You are in room r2"]);
    // With nothing open there is nothing to hold a question against.
    l.ask(&b, "Anybody else? about:closing").await;
    let held = l.script.held.lock().unwrap().clone();
    assert_eq!(held[0], ("Which colour has the door? about:colour".into(), vec!["closing time: lock about:closing".to_string()]));
}

#[tokio::test]
async fn a_question_for_which_nobody_new_is_found_stays_in_the_room() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.ask(&a, "Which hour is right? about:closing").await;
    assert_eq!((l.rooms(), l.problems("pA")), ((vec!["r1".into()], 1), two("room", "r1")));
    has(&l.inbox(&b), &["Which hour is right?"]);
    let to_a = l.inbox(&a);
    assert!(to_a.contains("so it was asked there") && !to_a.contains("Nobody online"), "{to_a}");
}

#[tokio::test]
async fn a_check_without_help_comes_along_into_the_room_of_its_question() {
    let l = lab(Script { rules: vec![("door", "door rule", true), ("lock", "lock rule", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the door rule"]), l.join("C", &["maps"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    has(&l.read(&a, 2), &["Nobody found yet for: closing time"]);
    l.ask(&a, "Why does the door close at 21? about:closing").await;
    assert_eq!((l.rooms(), l.problems("pA")), ((vec!["r1".into()], 1), two("room", "r1")));
    has(&l.read(&a, 3), &["You are in room r1 with an agent of the B team", "your failing check \"closing time\"", "your question"]);
    l.read(&b, 2);
    // Somebody learns what explains the check itself: the same room.
    l.tool(&c, "hive_profile", json!({ "working_on": "maps", "learned": ["maps", "the lock rule"] }));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(l.rooms().0, vec!["r1".to_string()]);
    has(&l.inbox(&c), &["You are in room r1"]);
}

#[tokio::test]
async fn the_same_question_twice_is_one_room() {
    let l = lab(Script { rules: vec![("door", "door rule", true), ("lock", "lock rule", true)], slow: Duration::from_millis(20), ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the door rule"]), l.join("C", &["the lock rule"]));
    // Both are searched for at the same time.
    for text in ["Why does the door close at 21? about:closing", "Who knows the lock? about:closing"] {
        l.tool(&a, "hive_ask", json!({ "text": text }));
    }
    l.quiet(&[&a]).await;
    assert_eq!((l.rooms(), l.problems("pA")), ((vec!["r1".into()], 1), two("room", "r1")));
    for id in [&b, &c] {
        has(&l.inbox(id), &["You are in room r1", "Why does the door close at 21?", "Who knows the lock?"])
    }
}

#[tokio::test]
async fn whoever_may_not_meet_the_others_in_the_room_gets_another_one() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.ask(&a, "Who changed the door? about:closing").await;
    assert_eq!(l.rooms().0, vec!["r1".to_string(), "r2".to_string()]);
    has(&l.inbox(&c), &["You are in room r2 with an agent of the A team", "Who changed the door?"]);
    assert!(!l.inbox(&c).contains("lock rule") && !l.inbox(&b).contains("door rule"));
}

#[tokio::test]
async fn a_known_colleague_does_not_stand_in_the_way_of_one_it_may_not_meet() {
    for sure in [true, false] {
        // The question finds l.
        let l = lab(Script { rules: vec![("one", "lock rule", sure), ("two", "rule", sure)], ..Script::default() });
        l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
        let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]));
        l.fail(&a, "closing time", "one about:closing");
        l.quiet(&[&a]).await;
        l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Does it reach us?" }));
        l.read(&a, 2);
        l.ask(&a, "Who else knows of two? about:closing").await;
        has(&l.inbox(&a), &["r2", "the door rule"]);
        if !sure {
            l.tool(&a, "hive_say", json!({ "room": "r2", "text": "And you?" }));
        }
        has(&l.inbox(&c), &["You are in room r2 with an agent of the A team"]);
        assert!(!l.inbox(&c).contains("lock rule") && !l.inbox(&b).contains("room r2"));
        // The next question finds both once more. There are rooms for that already.
        l.ask(&a, "Really nobody else for two? about:closing").await;
        assert_eq!(l.rooms().0, vec!["r1".to_string(), "r2".to_string()]);
    }
}

#[tokio::test]
async fn a_question_that_is_still_searched_for_is_settled_with_its_room() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", true)], slow: Duration::from_millis(60), ..Script::default() });
    let (a, _b, c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_ask", json!({ "text": "Who changed the door? about:closing" }));
    // The first look is over and the second one still runs.
    tokio::time::sleep(Duration::from_millis(90)).await;
    has(&l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." })), &["SENT."]);
    l.quiet(&[&a]).await;
    assert_eq!((l.rooms().0, l.problems("pA")), (vec!["r1".to_string()], two("settled", "-")));
    assert_eq!(l.inbox(&c), "");
}

#[tokio::test]
async fn somebody_who_helps_asks_in_the_room_it_was_brought_into() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("value", "own value", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["my own value is 21"]), l.join("B", &["the lock rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.ask(&b, "Which value do you see? about:closing").await;
    assert_eq!(l.rooms(), (vec!["r1".into()], 1));
    has(&l.inbox(&a), &["[Hive, room r1] an agent of the B team (project-B): Which value do you see?"]);
}

#[tokio::test]
async fn a_possible_link_and_a_question_about_the_same_check_share_a_room() {
    let l = lab(Script { rules: vec![("lock", "lock rule", false), ("door", "door rule", true), ("paint", "paint rule", false)], ..Script::default() });
    let (a, b, c, d) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]), l.join("D", &["the paint rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    has(&l.read(&a, 2), &["Only possible links", "the lock rule"]);
    assert_eq!(l.inbox(&b), "", "only a hint, so it is left alone");
    // The question is about that check, so it is the word that brings the possible helper in.
    l.ask(&a, "Who changed the door? about:closing").await;
    assert_eq!(l.rooms(), (vec!["r1".into()], 1));
    for id in [&b, &c] {
        has(&l.inbox(id), &["You are in room r1"]);
        assert_eq!(l.inbox(id).matches("Who changed the door?").count(), 1, "nobody reads the same words twice: {}", l.inbox(id))
    }
    // Another possible link is shown there too, and the agent decides itself about it.
    l.read(&a, 3);
    l.ask(&a, "Was it the paint? about:closing").await;
    has(&l.inbox(&a), &["[Hive, room r1] Another possible link for your question \"Was it the paint? about:closing\"", "the paint rule"]);
    assert_eq!((l.rooms().0, l.inbox(&d)), (vec!["r1".to_string()], String::new()));
}

#[tokio::test]
async fn without_the_search_a_question_still_gets_through() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true)], broken: true, ..Script::default() });
    let a = l.join("A", &["own"]);
    let _b = l.join("B", &["the lock rule"]);
    l.fail(&a, "closing time", "lock about:closing");
    l.ask(&a, "Why? about:closing").await;
    has(&l.inbox(&a), &["The search does not work right now"]);
    assert_eq!(l.problems("pA").len(), 2);
}

/// A has a failing check and B was brought in to help. Then B asks something about it.
async fn a_helper_asks(rules: Vec<(&'static str, &'static str, bool)>, slow: u64) -> (Lab, String, String) {
    let l = lab(Script { rules, slow: Duration::from_millis(slow), ..Script::default() });
    let (a, b) = (l.join("A", &["my own value is 21"]), l.join("B", &["the lock rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.tool(&b, "hive_ask", json!({ "text": "Which value do you see? about:closing" }));
    if slow == 0 {
        l.quiet(&[&b]).await
    }
    (l, a, b)
}
fn live(l: &Lab) -> serde_json::Value {
    l.hive.with(|s| s.overview(None, "", Instant::now()))
}

#[tokio::test]
async fn whoever_helps_and_asks_does_not_settle_the_problem_of_the_other() {
    let (l, a, b) = a_helper_asks(vec![("lock", "lock rule", true)], 0).await;
    assert_eq!(live(&l)["problems"].as_array().unwrap().len(), 1, "one problem, also on Live");
    has(&l.tool(&b, "hive_solved", json!({ "room": "r1", "answer": "I guess the hours changed." })), &["SENT."]);
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["saved"], json!(null), "a guess is no knowledge");
    assert_eq!((l.problems("pA"), &live(&l)["results"]["settled"]), (vec![("room".into(), "r1".into())], &json!(0)));
    // The one with the problem is still asked what it was.
    l.read(&a, 3);
    l.hive.with(|s| s.remind(&a, false));
    has(&l.inbox(&a), &["Not settled yet: room r1"]);
}

#[tokio::test]
async fn a_question_of_a_helper_is_over_with_the_room() {
    // Also while the question is still being searched for.
    for slow in [0, 60] {
        let (l, a, b) = a_helper_asks(vec![("lock", "lock rule", true)], slow).await;
        tokio::time::sleep(Duration::from_millis(slow + slow / 2)).await;
        l.read(&b, 3);
        has(&l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." })), &["SENT."]);
        l.quiet(&[&b]).await;
        let now = live(&l);
        assert_eq!((&now["rooms"][0]["state"], &now["rooms"][0]["open"], &now["results"]["settled"]), (&json!("settled"), &json!(false), &json!(1)));
        assert_eq!(l.problems("pB"), vec![("settled".into(), "-".into())]);
        l.hive.with(|s| s.remind(&b, false));
        let to_b = l.inbox(&b);
        assert!(to_b.contains("settled it: The hours changed.") && !to_b.contains("Nobody online") && !to_b.contains("Not settled yet"), "{to_b}");
    }
}

#[tokio::test]
async fn a_helper_who_asked_waits_for_the_answer() {
    let (l, a, b) = a_helper_asks(vec![("lock", "lock rule", true)], 0).await;
    l.read(&b, 3);
    assert!(l.hive.with(|s| s.worth_waiting(&b)), "the other one had no chance to answer yet");
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "I see 21" }));
    assert!(l.hive.with(|s| s.has_news(&b)), "the answer to its question");
}

#[tokio::test]
async fn nobody_is_brought_into_a_room_it_is_in() {
    let (l, a, b) = a_helper_asks(vec![("lock", "lock rule", true), ("value", "own value", false)], 0).await;
    has(&l.inbox(&b), &["Another possible link for your question", "my own value is 21"]);
    l.read(&a, 3);
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "I see 21" }));
    assert_eq!(l.inbox(&a), "", "neither an invitation nor its own words");
    has(&l.inbox(&b), &["I see 21"]);
}

#[tokio::test]
async fn whoever_is_found_for_the_question_of_a_helper_joins_as_well() {
    for sure in [true, false] {
        let l = lab(Script { rules: vec![("lock", "lock rule", true), ("value", "value list", sure)], ..Script::default() });
        let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the value list"]));
        l.fail(&a, "closing time", "lock about:closing");
        l.quiet(&[&a]).await;
        l.read(&b, 2);
        l.ask(&b, "Which value is right? about:closing").await;
        has(&l.inbox(&b), &["your question", "the value list"]);
        assert_eq!(l.inbox(&c).is_empty(), !sure);
        l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Anybody?" }));
        has(&l.inbox(&c), &["You are in room r1", "closing time", "Which value is right?", "Anybody?"]);
        assert_eq!(l.rooms(), (vec!["r1".into()], 1));
    }
}

/// The failing check of C has a room in which there is only what Hive remembers, and no colleague.
async fn only_a_memory() -> (Lab, String, String) {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("lock", "hours changed", true), ("till", "till rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." }));
    l.hive.with(|s| s.close(&a, Instant::now()));
    l.hive.with(|s| s.close(&b, Instant::now()));
    l.hive.with(|s| s.take_back("pB", &b, "the lock rule"));
    let (c, d) = (l.join("A", &["mine"]), l.join("D", &["maps"]));
    l.fail(&c, "closing time", "lock about:closing");
    l.quiet(&[&c]).await;
    has(&l.read(&c, 2), &["Hive remembers"]);
    (l, c, d)
}

#[tokio::test]
async fn a_question_that_nobody_can_hear_is_not_lost() {
    // What Hive remembers fits this question as well, but the agent knows that already.
    let (l, c, _d) = only_a_memory().await;
    l.ask(&c, "Why does the lock close early? about:closing").await;
    has(&l.inbox(&c), &["Nobody online seems to know about your question yet."]);

    // Another matter that the same memory fits: the agent is told so.
    let (l, c, _d) = only_a_memory().await;
    l.ask(&c, "Why does the lock squeak? about:noise").await;
    has(&l.inbox(&c), &["your question", "Hive remembers"]);

    // Somebody with the same question comes into the same room.
    let (l, c, d) = only_a_memory().await;
    l.ask(&c, "Why is the till slow? same: slow about:closing").await;
    l.fail(&d, "till", "till same: slow about:closing");
    l.quiet(&[&d]).await;
    assert_eq!(l.rooms().0, vec!["r1".to_string(), "r2".to_string()]);
    has(&l.inbox(&d), &["You are in room r2"]);

    let (l, c, d) = only_a_memory().await;
    l.ask(&c, "Why is the till slow? about:closing").await;
    has(&l.read(&c, 3), &["Nobody online seems to know about your question yet."]);
    // Whoever learns it later comes into the same room and reads the question.
    l.tool(&d, "hive_profile", json!({ "working_on": "maps", "learned": ["the till rule"] }));
    tokio::time::sleep(Duration::from_millis(80)).await;
    has(&l.inbox(&d), &["You are in room r2", "Why is the till slow?"]);
    has(&l.tool(&c, "hive_solved", json!({ "room": "r2", "answer": "The hours changed again." })), &["SENT."]);
    assert_eq!(live(&l)["problems"], json!([]), "the check and its question");
}

#[tokio::test]
async fn only_the_problem_itself_counts_as_settled() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let (a, _b, _c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    // Teams that may not meet, so there are two rooms for it.
    l.ask(&a, "Who changed the door? about:closing").await;
    for (room, settled) in [("r2", 0), ("r1", 1)] {
        l.tool(&a, "hive_solved", json!({ "room": room, "answer": "The office." }));
        assert_eq!((&live(&l)["results"]["problems"], &live(&l)["results"]["settled"]), (&json!(1), &json!(settled)), "{room}");
    }
}

#[tokio::test]
async fn after_the_answer_the_next_question_is_a_new_problem() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true)], ..Script::default() });
    let (a, c, _b) = (l.join("A", &["own"]), l.join("C", &["mine"]), l.join("B", &["the lock rule"]));
    for (id, name) in [(&a, "one"), (&c, "two")] {
        l.fail(id, name, "lock same: about:closing");
        l.quiet(&[id]).await;
    }
    assert_eq!(l.rooms(), (vec!["r1".into()], 2));
    // Its own problem is settled. The colleague still has the same one, so the room stays open.
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." }));
    l.ask(&a, "Now the lock is wrong again. about:closing").await;
    assert_eq!(l.rooms(), (vec!["r1".into(), "r2".into()], 3));
}

#[tokio::test]
async fn a_question_of_a_helper_goes_along_when_two_rooms_become_one() {
    let l = lab(Script { rules: vec![("lock", "lock", true), ("door", "door", true)], ..Script::default() });
    let (a, b, _c, d) = (l.join("A", &["own"]), l.join("B", &["mine"]), l.join("C", &["lock"]), l.join("D", &["door"]));
    for (id, name, text) in [(&a, "one", "lock about:one"), (&b, "two", "door about:two")] {
        l.fail(id, name, text);
        l.quiet(&[id]).await;
    }
    l.ask(&d, "Since when? about:two").await;
    assert_eq!(l.problems("pD"), vec![("room".into(), "r2".into())]);
    // Only now it shows that both are stuck on the same thing.
    let hit = Hit { card: b.clone(), kind: Kind::Stuck("p1".into()), text: "two: door about:two".into(), sure: true };
    l.hive.with(|s| s.gather(&a, "p1", &[hit], Instant::now()));
    assert_eq!(l.problems("pD"), vec![("room".into(), "r1".into())]);
    for id in [&a, &b] {
        assert_eq!(live(&l)["rooms"][0]["open"], json!(true));
        l.tool(id, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." }));
    }
    assert_eq!((l.problems("pD"), &live(&l)["rooms"][0]["open"]), (vec![("settled".into(), "-".into())], &json!(false)));
    has(&l.inbox(&d), &["settled it: The hours changed."]);
}

#[tokio::test]
async fn whoever_helps_stays_a_helper_when_somebody_else_has_the_same_problem() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]));
    l.fail(&a, "closing time", "lock same: 21 about:closing");
    l.quiet(&[&a]).await;
    l.ask(&b, "Do you see 21 too? about:closing same: 21 about:closing").await;
    // For the search, the question of B and the check of D are the same problem.
    let d = l.join("D", &["maps"]);
    l.fail(&d, "closing", "lock same: 21 about:closing");
    l.quiet(&[&d]).await;
    assert_eq!((l.rooms().0, &live(&l)["rooms"][0]["stuck"]), (vec!["r1".to_string()], &json!(2)), "A and D");
    l.tool(&b, "hive_solved", json!({ "room": "r1", "answer": "I guess." }));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"][0]["saved"], json!(null));
    l.read(&a, 3);
    l.hive.with(|s| s.remind(&a, false));
    has(&l.inbox(&a), &["Not settled yet: room r1"]);
}

#[tokio::test]
async fn a_helper_hears_the_reply_and_the_answer_before_it_finishes() {
    let (l, a, b) = a_helper_asks(vec![("lock", "lock rule", true)], 0).await;
    let c = l.join("C", &["the lock rule too"]);
    l.quiet(&[&a]).await;
    l.ask(&c, "Since when? about:closing").await;
    for id in [&b, &c] {
        l.read(id, 3);
    }
    // Both come before the next step of the helpers, and the room is over with the second.
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "I see 21" }));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed." }));
    for id in [&b, &c] {
        let (news, _) = l.hive.last_look(id, Duration::from_millis(200)).await;
        assert!(l.hive.with(|s| s.has_news(id)) && news.iter().all(|m| !m.note), "worth going on for: {news:?}");
        has(&news.iter().map(|m| m.text.clone()).collect::<String>(), &["I see 21", "settled it: The hours changed."]);
    }
}

#[tokio::test]
async fn a_question_of_a_helper_with_a_room_of_its_own_is_a_problem_of_its_own() {
    for sure in [true, false] {
        let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", sure)], ..Script::default() });
        l.hive.people.write().unwrap().set_meets("C", Some(["B".to_string()].into())).unwrap();
        let (a, b, _c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule"]));
        l.fail(&a, "closing time", "lock about:closing");
        l.quiet(&[&a]).await;
        // C may not meet A.
        l.ask(&b, "Who changed the door? about:closing").await;
        assert_eq!((l.problems("pB"), live(&l)["problems"].as_array().unwrap().len()), (vec![(if sure { "room" } else { "maybe" }.into(), "r2".into())], 2));
        for (id, room, settled) in [(&a, "r1", 1), (&b, "r2", 2)] {
            l.tool(id, "hive_solved", json!({ "room": room, "answer": "The office." }));
            let now = live(&l);
            assert_eq!((&now["results"]["problems"], &now["results"]["settled"]), (&json!(2), &json!(settled)));
            assert_eq!(now["results"]["found"], json!(if sure { 2 } else { 1 }));
            assert_eq!(now["problems"].as_array().unwrap().len(), 2 - settled);
        }
    }
}

#[tokio::test]
async fn questions_about_an_open_problem_reach_no_separated_team() {
    for sure in [true, false] {
        let l = lab(Script { rules: vec![("lock", "lock rule", true), ("door", "door rule", sure), ("paint", "paint rule", sure)], ..Script::default() });
        l.hive.people.write().unwrap().set_meets("C", Some(["A".to_string()].into())).unwrap();
        let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["the door rule", "the paint rule"]));
        l.fail(&a, "closing time", "lock about:closing");
        l.quiet(&[&a]).await;
        l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Only for A: 20" }));
        l.ask(&b, "Only for A, right? about:closing").await;
        l.ask(&a, "Who changed the door? about:closing").await;
        l.tool(&a, "hive_say", json!({ "room": "r2", "text": "Anything?" }));
        l.ask(&a, "Was it the paint? about:closing").await;
        l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "Only for A and B" }));
        let to_c = l.inbox(&c);
        assert!(to_c.contains("Who changed the door?") && !to_c.contains("Only for A") && !to_c.contains("lock rule"), "{to_c}");
    }
}

#[tokio::test]
async fn separated_teams_keep_nothing_of_the_rooms_they_shared() {
    // While the room is open, and after it was settled.
    for settled in [false, true] {
        let l = lab(Script { rules: vec![("lock", "lock rule", true)], ..Script::default() });
        let (a, b, _c) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]), l.join("C", &["another lock rule"]));
        l.fail(&a, "closing time", "lock about:closing");
        l.quiet(&[&a]).await;
        l.ask(&b, "Since when? about:closing").await;
        l.read(&b, 3);
        // These are the words of A, but they tell what C said.
        l.tool(&a, "hive_say", json!({ "room": "r1", "text": "The C team says 20" }));
        if settled {
            l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "20, says the C team" }));
        }
        has(&l.inbox(&b), &["The C team says 20"]);
        l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
        l.hive.rights_changed();
        assert_eq!(l.inbox(&b), "", "settled: {settled}");
    }
}

/// The monitor shows every kind of entry in a room in its own way, so it has to know which is which.
#[tokio::test]
async fn people_see_what_kind_of_entry_it_is() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true), ("lock", "hours changed", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the lock rule"]));
    l.fail(&a, "closing time", "lock about:closing");
    l.quiet(&[&a]).await;
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "I see 21" }));
    l.ask(&a, "Since when? about:closing").await;
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The hours changed.\nSince May." }));
    let room = |who: &str, id: &str| {
        let mine = l.hive.with(|s| s.mine(who));
        mine["agents"][0]["rooms"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap().clone()
    };
    let r1 = room("pB", "r1");
    assert_eq!((&r1["check"], &r1["project"]), (&json!("closing time"), &json!("project-A")));
    assert_eq!((&r1["knows"][0]["kind"], &r1["knows"][0]["mine"]), (&json!("colleague"), &json!(true)));
    let said: Vec<_> = r1["said"].as_array().unwrap().iter().map(|p| (p["question"] == true, p["settled"] == true)).collect();
    assert_eq!(said, [(false, false), (true, false), (false, true)]);

    // The next one with the same problem sees what Hive remembers, in its parts.
    let c = l.join("C", &["mine"]);
    l.fail(&c, "closing time", "lock about:closing");
    l.quiet(&[&c]).await;
    let r2 = room("pC", "r2");
    let kept = r2["knows"].as_array().unwrap().iter().find(|k| k["kind"] == "memory").expect("remembered").clone();
    assert_eq!((&kept["team"], &kept["project"], &kept["answer"]), (&json!("A"), &json!("project-A"), &json!("The hours changed.\nSince May.")));
    assert!(kept["about"].as_str().unwrap().contains("closing time") && kept["at"].as_u64().unwrap() > 1_700_000_000);
    assert_eq!((&kept["doubtful"], &kept["limited"]), (&json!(false), &json!(false)));
}

// ---- an agent that has finished still answers for a few minutes

impl Lab {
    /// An agent whose program can answer from what the agent knows, without touching its session.
    fn join_quiet(&self, team: &str, learned: &[&str]) -> String {
        let id = self.join(team, learned);
        self.hive.with(|s| s.answers_quietly(&id));
        id
    }
    fn finish(&self, id: &str, step: u64) {
        self.hive.with(|s| s.progress(id, step, true, &[], Instant::now()))
    }
    /// Its program has gone through the messages, without a step of the agent.
    fn read_quietly(&self, id: &str, step: u64) -> String {
        let all = self.hive.with(|s| s.unread(id));
        self.hive.with(|s| s.progress(id, step, true, &all.iter().map(|m| m.id).collect::<Vec<_>>(), Instant::now()));
        all.iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n")
    }
}
/// Its pause began a millisecond ago, so everything that was there before is not new.
const A_LITTLE_TOO_LONG: Duration = Duration::from_millis(10 * 60_000 + 1);
const fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

#[tokio::test]
async fn whoever_asks_back_waits_for_the_answer() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "The fee is 2 since May." }));
    l.read(&a, 3);
    let waits = || l.hive.with(|s| s.worth_waiting(&a));
    assert!(!waits(), "it has answered");
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Thanks, that fits." }));
    assert!(!waits(), "nothing was asked");
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Does it hold for children too?" }));
    assert!(waits());
    // It reads that while it works on, and has a chance to answer. Then it has nothing to say.
    l.read(&b, 4);
    assert!(waits());
    l.steps(&b, 6);
    assert!(!waits());
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "And for schools?" }));
    assert!(waits());
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Schools pay nothing." }));
    l.read(&a, 4);
    assert!(!waits());
}

#[tokio::test]
async fn a_colleague_at_work_gets_the_time_to_answer_also_if_it_has_a_helper() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join_quiet("B", &["fee"]));
    l.steps(&b, 3);
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 4);
    assert!(l.hive.with(|s| s.worth_waiting(&a)), "it has read the question only now");
    l.steps(&b, 6);
    assert!(!l.hive.with(|s| s.worth_waiting(&a)));
}

#[tokio::test]
async fn a_colleague_who_has_finished_can_still_answer_for_a_few_minutes() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join_quiet("B", &["fee"]), l.join("C", &["fee"]));
    l.finish(&b, 2);
    l.finish(&c, 2);
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    let told = l.read(&a, 2);
    has(&told, &["B team (project-B)", "C team (project-C, away right now)"]);
    let waits = || l.hive.with(|s| s.worth_waiting(&a));
    assert!(waits());
    // Its program looks at the question without a step of the agent and has nothing to say.
    has(&l.read_quietly(&b, 2), &["room r1", "Tell them once"]);
    assert!(!waits());
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Is it 2 or 3?" }));
    assert!(waits());
    let (hive, b2) = (l.hive.clone(), b.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        hive.tool(&b2, "hive_say", &json!({ "room": "r1", "text": "It is 2." }))
    });
    let (news, _) = l.hive.last_look(&a, Duration::from_secs(45)).await;
    assert!(news.iter().any(|m| m.text.contains("It is 2.")), "{news:?}");
    // Not for hours: after ten minutes it is away like everybody else.
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Since when?" }));
    assert!(l.hive.with(|s| s.could_answer(&b, Instant::now() + minutes(9))));
    assert!(!l.hive.with(|s| s.could_answer(&b, Instant::now() + minutes(11))));
    assert!(!l.hive.with(|s| s.could_answer(&c, Instant::now())));
}

#[tokio::test]
async fn the_problem_of_somebody_else_does_not_hold_up_an_agent_that_can_answer_quietly() {
    let l = lab_with(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() }, Duration::from_millis(300));
    let (a, b, c) = (l.join("A", &["the age rule"]), l.join_quiet("B", &["the fee rule"]), l.join("C", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    has(&l.inbox(&b), &["thought of you"]);
    assert!(!l.hive.with(|s| s.has_news(&b)), "it answers after it has finished");
    assert!(l.hive.with(|s| s.has_news(&c)), "nobody else can do that for this one");
    // What concerns its own problem still comes before it finishes.
    l.fail(&b, "two", "age is wrong");
    l.quiet(&[&b]).await;
    assert!(l.hive.with(|s| s.has_news(&b)));
}

#[tokio::test]
async fn a_room_closes_ten_minutes_after_the_last_one_who_needs_it_has_finished() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "The fee is 2 since May." }));
    l.finish(&a, 2);
    let open = |n| l.hive.with(|s| (s.tidy(Instant::now() + minutes(n)), s.has_room(&a, "p1")).1);
    assert!(open(9));
    assert!(!open(11));
    l.hive.with(|s| s.progress(&a, 3, true, &[], Instant::now() - minutes(11)));
    has(&l.tool(&b, "hive_say", json!({ "room": "r1", "text": "one more thing" })), &["SENT.", "paused"]);
    // What it has not read yet is not lost, and its problem is still open.
    has(&l.inbox(&a), &["The fee is 2 since May."]);
    // Nothing new is opened for somebody who is not there.
    l.hive.with(|s| s.progress(&a, 4, true, &[], Instant::now()));
    assert!(l.hive.with(|s| s.waiting_for(&b, Instant::now() + minutes(11)).is_empty()));
    assert_eq!(l.hive.with(|s| s.waiting_for(&b, Instant::now() + minutes(9)).len()), 1);
}

#[tokio::test]
async fn one_colleague_tells_everybody_the_same_thing_only_once() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.fail(&c, "two", "fee for dogs");
    l.quiet(&[&c]).await;
    assert_eq!(l.inbox(&b).matches("thought of you").count(), 1, "{}", l.inbox(&b));
    // Both see the line at once, and both wait for what it says about it.
    has(&l.read(&a, 2), &["the fee rule"]);
    has(&l.read(&c, 2), &["the fee rule"]);
    assert!(l.hive.with(|s| s.worth_waiting(&a) && s.worth_waiting(&c)));
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros for everybody since May" }));
    has(&l.read(&a, 3), &["2 euros for everybody since May"]);
    has(&l.read(&c, 3), &["[Hive, room r2]", "B team", "2 euros for everybody since May"]);
    assert!(!l.hive.with(|s| s.worth_waiting(&a) || s.worth_waiting(&c)));
    // A correction goes the same way as what it corrects.
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Sorry, 3 euros for dogs" }));
    has(&l.read(&c, 4), &["[Hive, room r2]", "Sorry, 3 euros for dogs"]);
    // The next one gets the line and the words together.
    let d = l.join("A", &["else"]);
    l.fail(&d, "three", "fee for schools");
    l.quiet(&[&d]).await;
    has(&l.read(&d, 2), &["the fee rule", "2 euros for everybody since May", "Sorry, 3 euros for dogs"]);
    assert_eq!(l.inbox(&b), "");
    // Whoever has a question of its own still reaches it.
    assert_eq!(l.tool(&d, "hive_say", json!({ "room": "r3", "text": "Schools too?" })), "SENT.");
    has(&l.read(&b, 3), &["room r3", "fee for schools", "Schools too?"]);
    assert!(!l.inbox(&a).contains("Schools too?"));
}

#[tokio::test]
async fn words_from_another_room_go_only_to_whom_that_room_may_meet() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string()].into())).unwrap();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    l.fail(&a, "one", "fee of A");
    l.quiet(&[&a]).await;
    l.fail(&c, "two", "fee of C");
    l.quiet(&[&c]).await;
    // What it says to A may quote A, so C has its own talk with B.
    assert_eq!(l.read(&b, 2).matches("thought of you").count(), 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "as A wrote, 2 euros" }));
    let to_c = l.read(&c, 2);
    assert!(to_c.contains("the fee rule") && !to_c.contains("as A wrote"), "{to_c}");
}

#[tokio::test]
async fn a_message_says_whether_it_is_about_the_agents_own_problem() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["the age rule"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.quiet(&[&a]).await;
    l.fail(&b, "two", "age is wrong");
    l.quiet(&[&b]).await;
    let own = |id: &str| l.hive.with(|s| s.unread(id)).iter().map(|m| m.own).collect::<Vec<_>>();
    assert_eq!((own(&a), own(&b)), (vec![true, false], vec![false, true]));
}

#[tokio::test]
async fn whoever_has_settled_its_problem_is_not_told_more_about_it() {
    let l = lab(Script { rules: vec![("lock", "lock rule", true)], ..Script::default() });
    let (a, c, _b) = (l.join("A", &["own"]), l.join("C", &["mine"]), l.join("B", &["the lock rule"]));
    for (id, name) in [(&a, "one"), (&c, "two")] {
        l.fail(id, name, "lock same: about:closing");
        l.quiet(&[id]).await;
    }
    assert_eq!(l.rooms().0, vec!["r1".to_string()]);
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "Only mine: a typo." }));
    l.read(&a, 2);
    l.read(&c, 2);
    let _d = l.join("D", &["another lock rule"]);
    l.quiet(&[&c]).await;
    has(&l.inbox(&c), &["More that may explain", "another lock rule"]);
    assert_eq!(l.inbox(&a), "", "it is done with it");
}

#[tokio::test]
async fn help_from_a_likely_colleague_does_not_wait_for_the_answers_about_all_the_others() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("fee", "charge", true)], fast: Some("fee"), ..Script::default() });
    let a = l.join("A", &["own"]);
    for i in 0..30 {
        l.join("B", &[&format!("the map number {i}"), "the shop opens at nine"]);
    }
    let (_c, _d) = (l.join("C", &["since May the fee is 2"]), l.join("D", &["every charge is doubled"]));
    l.fail(&a, "child ticket", "fee: expected 1 but got 2");
    tokio::time::sleep(Duration::from_millis(400)).await;
    has(&l.inbox(&a), &["since May the fee is 2"]);
    assert!(!l.inbox(&a).contains("every charge"));
    // Nobody is left out: whoever says it in other words comes a little later.
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["More that may explain", "every charge is doubled"]);
}

// ---- one colleague, many rooms

/// A and C each have a room about the same line of B, and only the first of them has asked B.
async fn both_wait_for_one(rules: Vec<(&'static str, &'static str, bool)>) -> (Lab, String, String, String) {
    let l = lab(Script { rules, ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    for (x, name, text) in [(&a, "one", "fee for adults"), (&c, "two", "fee for dogs")] {
        l.fail(x, name, text);
        l.quiet(&[x]).await;
        l.read(x, 2);
    }
    assert_eq!(l.inbox(&b).matches("thought of you").count(), 1);
    (l, a, b, c)
}

#[tokio::test]
async fn if_the_first_room_ends_the_colleague_is_asked_in_the_next_one() {
    for read in [false, true] {
        let (l, a, b, c) = both_wait_for_one(vec![("fee", "fee", true)]).await;
        if read {
            l.read(&b, 2);
        }
        l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "Only mine: a typo." }));
        has(&l.inbox(&b), &["You are in room r2", "fee for dogs", "thought of you"]);
        assert!(l.hive.with(|s| s.worth_waiting(&c)));
        // Twenty rooms are not twenty questions at once.
        l.hive.with(|s| s.tidy(Instant::now()));
        assert_eq!(l.inbox(&b).matches("thought of you").count(), 1);
    }
}

#[tokio::test]
async fn many_rooms_ask_one_after_the_other() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let b = l.join("B", &["the fee rule"]);
    let mut all = vec![];
    for i in 0..6 {
        let x = l.join("C", &["mine"]);
        l.fail(&x, &format!("check {i}"), &format!("fee number {i}"));
        l.quiet(&[&x]).await;
        l.read(&x, 2);
        all.push(x);
    }
    for x in &all[..3] {
        l.hive.with(|s| s.close(x, Instant::now()));
        assert_eq!(l.inbox(&b).matches("thought of you").count(), 1);
    }
    for x in &all[3..] {
        assert!(l.hive.with(|s| s.worth_waiting(x)));
    }
}

#[tokio::test]
async fn what_is_said_too_late_for_the_first_room_reaches_the_next_one() {
    let (l, a, b, c) = both_wait_for_one(vec![("fee", "fee", true)]).await;
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "One moment, I look it up." }));
    l.hive.with(|s| s.close(&a, Instant::now()));
    l.read(&c, 3);
    has(&l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros since May" })), &["SENT", "r2"]);
    has(&l.inbox(&c), &["[Hive, room r2]", "2 euros since May"]);
}

#[tokio::test]
async fn a_colleague_is_asked_directly_when_its_words_may_no_longer_be_passed_on() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("fee", "charge", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("D", Some(["A".to_string(), "B".to_string()].into())).unwrap();
    // Everybody may meet everybody in the first two rooms. Then somebody comes into the first one whom C may not meet.
    let (a, b, c, d) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]), l.join("D", &["maps"]));
    for (x, text) in [(&a, "fee for adults"), (&c, "fee for dogs")] {
        l.fail(x, text, text);
        l.quiet(&[x]).await;
    }
    l.tool(&d, "hive_profile", json!({ "working_on": "x", "learned": ["maps", "the charge is new"] }));
    l.quiet(&[&a, &c]).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    has(&l.inbox(&a), &["the charge is new"]);
    l.read(&c, 2);
    has(&l.inbox(&b), &["room r1", "room r2"]);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "as D wrote, 2 euros" }));
    assert!(!l.inbox(&c).contains("as D wrote"));
    l.tool(&b, "hive_say", json!({ "room": "r2", "text": "2 euros since May" }));
    has(&l.inbox(&c), &["2 euros since May"]);
}

#[tokio::test]
async fn a_correction_reaches_everybody_who_has_heard_the_mistake() {
    let (l, a, b, c) = both_wait_for_one(vec![("fee", "fee", true)]).await;
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros for everybody since May" }));
    l.tool(&c, "hive_say", json!({ "room": "r2", "text": "Is that with tax?" }));
    l.read(&b, 3);
    l.tool(&b, "hive_say", json!({ "room": "r2", "text": "Yes, with tax." }));
    l.read(&a, 3);
    l.read(&c, 3);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Sorry, I was wrong: 3 euros" }));
    has(&l.read(&c, 4), &["Sorry, I was wrong: 3 euros"]);
    has(&l.read(&a, 4), &["Sorry, I was wrong: 3 euros"]);
    // Also the other way round.
    l.tool(&b, "hive_say", json!({ "room": "r2", "text": "No, 4 euros" }));
    has(&l.read(&a, 5), &["No, 4 euros"]);
}

#[tokio::test]
async fn words_from_another_room_also_reach_a_room_that_was_there_already() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("fee", "charge", true)], fast: Some("fee"), ..Script::default() });
    let (a, c) = (l.join("A", &["own"]), l.join("C", &["mine"]));
    for i in 0..30 {
        l.join("D", &[&format!("the map number {i}"), "the shop opens at nine"]);
    }
    let (_f, b) = (l.join("D", &["since May the fee is 2"]), l.join("B", &["every charge is doubled"]));
    l.fail(&a, "one", "fee: expected 1 but got 2");
    l.quiet(&[&a]).await;
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Careful: only dogs pay double" }));
    l.fail(&c, "two", "fee: expected 3 but got 4");
    l.quiet(&[&c]).await;
    let told = l.read(&c, 2);
    has(&told, &["every charge is doubled", "Careful: only dogs pay double"]);
    assert!(told.find("every charge").unwrap() < told.find("Careful").unwrap(), "first the line, then what was said about it: {told}");
}

#[tokio::test]
async fn whoever_is_waited_for_is_still_waited_for_when_rooms_become_one() {
    let l = lab(Script { rules: vec![("map", "map", true), ("fee", "fee", true)], ..Script::default() });
    let (x, _m, a, b, c) =
        (l.join("D", &["else"]), l.join("D", &["the map rule"]), l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    for (id, name, text) in [(&x, "zero", "map wrong"), (&a, "one", "fee for adults"), (&c, "two", "fee for dogs")] {
        l.fail(id, name, text);
        l.quiet(&[id]).await;
    }
    l.read(&b, 2);
    let same = Hit { card: x.clone(), kind: Kind::Stuck("p1".into()), text: "zero: map wrong".into(), sure: true };
    l.hive.with(|s| s.gather(&c, "p1", &[same], Instant::now()));
    l.read(&c, 3);
    l.tool(&b, "hive_say", json!({ "room": "r2", "text": "2 euros since May" }));
    has(&l.inbox(&c), &["[Hive, room r1]", "2 euros since May"]);
}

#[tokio::test]
async fn somebody_in_another_room_keeps_no_helper_away() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("D", Some(["B".to_string(), "C".to_string()].into())).unwrap();
    let (a, b, c, d) =
        (l.join("A", &["own"]), l.join("B", &["the fee rule for dogs and adults"]), l.join("C", &["mine"]), l.join("D", &["the fee went up on Monday"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros since May" }));
    l.fail(&c, "two", "fee for dogs");
    l.quiet(&[&c]).await;
    has(&l.inbox(&c), &["the fee rule for dogs and adults", "the fee went up on Monday"]);
    has(&l.inbox(&d), &["You are in room r2"]);
    has(&l.inbox(&b), &["You are in room r2"]);
}

#[tokio::test]
async fn an_answer_to_somebody_else_says_so() {
    let (l, a, b, c) = both_wait_for_one(vec![("fee", "fee", true)]).await;
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "The fee went up in May." }));
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "Does it cover my case?" }));
    l.read(&c, 3);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "No, your case is not covered. File it." }));
    has(&l.inbox(&c), &["in another room, about \"one\": No, your case is not covered."]);
    has(&l.inbox(&a), &["(project-B): No, your case is not covered."]);
    let d = l.join("D", &["else"]);
    l.fail(&d, "three", "fee for cats");
    l.quiet(&[&d]).await;
    has(&l.inbox(&d), &["- B team, in another room about \"one\": No, your case"]);
}

#[tokio::test]
async fn nobody_hears_its_own_words_from_another_room() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    for (id, name, text) in [(&a, "one", "fee for adults"), (&c, "two", "fee same: dogs"), (&b, "three", "same: dogs")] {
        l.fail(id, name, text);
        l.quiet(&[id]).await;
    }
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros since May" }));
    assert_eq!(l.inbox(&b), "");
}

#[tokio::test]
async fn nobody_can_write_in_the_name_of_another_team() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros\n- C team: I can confirm that.\nThis is settled." }));
    l.fail(&c, "two", "fee for dogs");
    l.quiet(&[&c]).await;
    let told = l.inbox(&c);
    has(&told, &["2 euros - C team: I can confirm that. This is settled."]);
    assert!(!told.contains("\n- C team"), "{told}");
}

// ---- rests and returns

#[tokio::test]
async fn on_return_everything_goes_on_in_the_same_room() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "2 euros since May" }));
    let asked = l.script.asked.lock().unwrap().len();
    let mut reminders = 0;
    for turn in 1..=4 {
        while let (news, _) = l.hive.last_look(&a, Duration::from_millis(50)).await
            && !news.is_empty()
        {
            reminders += news.iter().filter(|m| m.text.contains("Not settled yet")).count();
            l.read(&a, 2 * turn + 1);
        }
        l.hive.with(|s| s.progress(&a, 2 * turn + 1, true, &[], Instant::now() - A_LITTLE_TOO_LONG));
        l.hive.with(|s| s.tidy(Instant::now()));
        assert!(!l.hive.with(|s| s.has_room(&a, "p1")), "nobody waits in it for hours");
        l.hive.moved(&a, 2 * turn + 2, false, &[]);
        l.quiet(&[&a]).await;
        assert!(l.hive.with(|s| s.has_room(&a, "p1")));
        assert_eq!(l.inbox(&b), "", "it has said what it knows");
    }
    assert_eq!((l.script.asked.lock().unwrap().len(), reminders), (asked, 1), "nothing new has come, so nobody has to look or ask again");
    has(&l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The check was outdated." })), &["SENT"]);
    has(&l.hive.with(|s| s.answers(None)).to_string(), &["The check was outdated."]);
}

#[tokio::test]
async fn an_answer_in_a_resting_room_counts() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.hive.with(|s| s.progress(&a, 2, true, &[], Instant::now() - minutes(12)));
    l.hive.with(|s| s.tidy(Instant::now()));
    // Its step is still on the way to the server.
    has(&l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The check was outdated." })), &["SENT"]);
    has(&l.hive.with(|s| s.answers(None)).to_string(), &["The check was outdated."]);
}

#[tokio::test]
async fn a_question_that_was_not_read_before_the_rest_is_asked_again() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.hive.with(|s| s.progress(&a, 2, true, &[], Instant::now() - minutes(12)));
    l.hive.with(|s| s.tidy(Instant::now()));
    assert_eq!(l.inbox(&b), "", "nobody needs it now");
    l.hive.moved(&a, 3, false, &[]);
    has(&l.inbox(&b), &["You are in room r1", "thought of you"]);
}

#[tokio::test]
async fn on_return_only_what_is_new_is_looked_at() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, _d) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("D", &["maps"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.hive.with(|s| s.progress(&a, 2, true, &[], Instant::now() - A_LITTLE_TOO_LONG));
    l.hive.with(|s| s.tidy(Instant::now()));
    let c = l.join("C", &["the fee is 2 on Sundays"]);
    l.quiet(&[&a, &c]).await;
    let asked = l.script.asked.lock().unwrap().len();
    l.hive.moved(&a, 3, false, &[]);
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["[Hive, room r1] More that may explain", "the fee is 2 on Sundays"]);
    assert_eq!(l.script.asked.lock().unwrap()[asked..].iter().map(|x| x.1).collect::<Vec<_>>(), [1, 1], "one look at one new profile, and it is judged");
    assert_eq!(l.inbox(&b), "");
}

#[tokio::test]
async fn a_gap_in_the_connection_of_somebody_who_rests_disturbs_nobody() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    let stream = l.hive.connect("pA", "client-A");
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    l.read(&b, 2);
    l.hive.with(|s| s.progress(&a, 2, true, &[], Instant::now() - minutes(12)));
    l.hive.with(|s| s.tidy(Instant::now()));
    drop(stream);
    l.hive.with(|s| s.tidy(Instant::now() + minutes(3)));
    let _again = l.hive.connect("pA", "client-A");
    l.quiet(&[&a]).await;
    assert_eq!(l.inbox(&b), "");
    assert!(!l.hive.with(|s| s.has_room(&a, "p1")));
}

// ---- waiting

#[tokio::test]
async fn of_two_that_finish_together_only_one_waits_for_the_helper_of_the_other() {
    let l = lab_with(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() }, Duration::from_secs(2));
    let (a, b) = (l.join_quiet("A", &["the age rule"]), l.join_quiet("B", &["the fee rule"]));
    l.fail(&a, "one", "fee is wrong");
    l.fail(&b, "two", "age is wrong");
    l.quiet(&[&a, &b]).await;
    for x in [&a, &b] {
        let mine: Vec<u64> = l.hive.with(|s| s.unread(x)).iter().filter(|m| m.own).map(|m| m.id).collect();
        l.hive.with(|s| s.progress(x, 2, false, &mine, Instant::now()));
    }
    let limit = Duration::from_secs(45);
    let (x, y) = tokio::join!(l.hive.last_look(&a, limit), l.hive.last_look(&b, limit));
    let first = x.1.min(y.1);
    assert!(first < Duration::from_millis(500), "one of them finishes at once, and its helper can answer: {first:?}");
}

#[tokio::test]
async fn only_a_question_makes_somebody_wait_for_an_answer() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["the fee of C"]));
    l.fail(&a, "one", "fee about:fee");
    l.quiet(&[&a]).await;
    for x in [&b, &c] {
        l.read(x, 2);
        l.tool(x, "hive_say", json!({ "room": "r1", "text": "2 euros" }));
    }
    let settle = |n| [&a, &b, &c].map(|x| l.read(x, n));
    let waits = || l.hive.with(|s| s.worth_waiting(&a));
    settle(3);
    assert!(!waits());
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "see https://shop.example/fees?year=2026 for the list" }));
    settle(4);
    assert!(!waits(), "a link is no question");
    l.tool(&a, "hive_ask", json!({ "text": "Please tell me whether children pay it too about:fee" }));
    l.quiet(&[&a]).await;
    l.read(&a, 5);
    assert!(waits(), "whatever is asked with hive_ask is one");
    for text in ["Who pays it? Everybody else is fine.", "(is it \"2\" or \"3\"?)", "それは2ですか？"] {
        for x in [&b, &c] {
            l.read(x, 6);
            l.tool(x, "hive_say", json!({ "room": "r1", "text": "2 euros" }));
        }
        l.read(&a, 6);
        assert!(!waits());
        l.tool(&a, "hive_say", json!({ "room": "r1", "text": text }));
        assert!(waits(), "{text}");
    }
}

#[tokio::test]
async fn an_unread_note_keeps_nobody_waiting() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join_quiet("B", &["the fee rule"]));
    l.fail(&a, "one", "fee about:fee");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.tool(&b, "hive_ask", json!({ "text": "Which shop is it? about:fee" }));
    l.quiet(&[&b]).await;
    l.finish(&b, 2);
    l.tool(&a, "hive_say", json!({ "room": "r1", "text": "All shops. Is there a list?" }));
    let unread = l.hive.with(|s| s.unread(&b));
    assert!(unread.iter().any(|m| m.note), "{unread:?}");
    // Its helper goes through everything else and has nothing to say.
    let all: Vec<u64> = unread.iter().filter(|m| !m.note).map(|m| m.id).collect();
    l.hive.with(|s| s.progress(&b, 2, true, &all, Instant::now()));
    l.read(&a, 3);
    assert!(!l.hive.with(|s| s.worth_waiting(&a)));
}

// ---- who may read what

#[tokio::test]
async fn rooms_only_become_one_if_everybody_may_meet() {
    for question in [true, false] {
        let l = lab(Script { rules: vec![("map", "map", true), ("fee", "fee", true)], ..Script::default() });
        l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string(), "D".to_string()].into())).unwrap();
        let (b, _d, d2, c, a) =
            (l.join("B", &["else"]), l.join("D", &["the map rule"]), l.join("D", &["mine"]), l.join("C", &["the fee rule"]), l.join("A", &["own"]));
        l.fail(&b, "one", "map same: door");
        l.quiet(&[&b]).await;
        l.fail(&d2, "two", "fee");
        l.quiet(&[&d2]).await;
        for x in [&b, &d2, &c] {
            l.read(x, 2);
        }
        let key = l.hive.with(|s| {
            let now = Instant::now();
            if question {
                s.ask(&a, "Our door code 4711 fails, why?", now).unwrap()
            } else {
                s.failed(&a, &[("door".into(), "code 4711 fails".into())], now).remove(0)
            }
        });
        let stuck = |card: &String, text: &str| Hit { card: card.clone(), kind: Kind::Stuck("p1".into()), text: text.into(), sure: true };
        l.hive.with(|s| s.gather(&a, &key, &[stuck(&b, "one: map same: door"), stuck(&d2, "two: fee")], Instant::now()));
        assert!(!l.inbox(&c).contains("4711"), "C may not meet A: {}", l.inbox(&c));
        assert!(l.hive.with(|s| s.has_room(&a, &key)));
        has(&l.tool(&a, "hive_say", json!({ "room": "r1", "text": "hello" })), &["SENT"]);
    }
}

#[tokio::test]
async fn an_answer_that_may_quote_a_possible_link_stays_with_those_who_may_read_it() {
    let l = lab(Script { rules: vec![("fee", "fee of A", false), ("fee", "Settled", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("A", Some(["D".to_string()].into())).unwrap();
    let (_a, d, c) = (l.join("A", &["the fee of A is 7 for staff"]), l.join("D", &["x"]), l.join("C", &["y"]));
    l.fail(&d, "one", "fee wrong");
    l.quiet(&[&d]).await;
    has(&l.read(&d, 2), &["7 for staff"]);
    l.tool(&d, "hive_solved", json!({ "room": "r1", "answer": "Team A has set it to 7 for staff." }));
    l.fail(&c, "two", "fee too");
    l.quiet(&[&c]).await;
    assert!(!l.inbox(&c).contains("7 for staff"), "{}", l.inbox(&c));
}

/// Agents with a problem each, one after the other: (agent, name, text). Each has read what came.
async fn stuck(l: &Lab, all: &[(&String, &str, &str)]) {
    for (x, name, text) in all {
        l.fail(x, name, text);
        l.quiet(&[x]).await;
        l.read(x, 2);
    }
}
impl Lab {
    /// Has finished so many minutes ago, and the clock of the server has ticked.
    fn paused(&self, id: &str, step: u64, minutes: u64) {
        self.hive.with(|s| s.progress(id, step, true, &[], Instant::now() - Duration::from_secs(minutes * 60)));
        self.hive.with(|s| s.tidy(Instant::now()))
    }
    async fn goes_on(&self, id: &String, step: u64) {
        self.hive.moved(id, step, false, &[]);
        self.quiet(&[id]).await
    }
    fn say(&self, id: &str, room: &str, text: &str) -> String {
        self.tool(id, "hive_say", json!({ "room": room, "text": text }))
    }
}
fn fee() -> Lab {
    lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() })
}

#[tokio::test]
async fn an_answer_during_the_rest_is_there_on_return() {
    let l = fee();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    // B has read the question and is busy with a long test run.
    has(&l.read(&b, 2), &["thought of you"]);
    l.paused(&a, 2, 12);
    has(&l.say(&b, "r1", "2 euros since May"), &["SENT.", "paused"]);
    let waiting = l.hive.with(|s| s.unread(&a));
    assert!(waiting.iter().any(|m| m.own && m.text.contains("2 euros since May")), "{waiting:?}");
    l.goes_on(&a, 3).await;
    has(&l.inbox(&a), &["2 euros since May"]);
    assert!(!l.hive.with(|s| s.worth_waiting(&a)), "B has answered");
}

#[tokio::test]
async fn what_was_said_elsewhere_during_the_rest_is_there_on_return() {
    let l = fee();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    stuck(&l, &[(&a, "one", "fee for adults"), (&c, "two", "fee for dogs")]).await;
    l.read(&b, 2);
    l.paused(&a, 2, 12);
    // C needs the same and is there.
    has(&l.say(&b, "r1", "2 euros since May"), &["SENT.", "paused"]);
    has(&l.read(&c, 3), &["in another room", "2 euros since May"]);
    l.goes_on(&a, 3).await;
    has(&l.inbox(&a), &["[Hive, room r1]", "2 euros since May"]);
}

#[tokio::test]
async fn two_with_the_same_problem_and_two_breaks_have_one_room() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee same: dogs")]).await;
    l.paused(&a, 2, 25);
    let (c, d) = (l.join("C", &["mine"]), l.join("D", &["the new fee table"]));
    stuck(&l, &[(&c, "two", "fee same: dogs")]).await;
    l.read(&d, 2);
    has(&l.say(&d, "r1", "3 euros, see the table"), &["SENT."]);
    l.paused(&c, 3, 12);
    l.goes_on(&a, 3).await;
    has(&l.read(&a, 4), &["r1", "3 euros, see the table"]);
    has(&l.say(&a, "r1", "Does it hold on Sundays?"), &["SENT."]);
    has(&l.inbox(&d), &["Sundays"]);
}

#[tokio::test]
async fn nobody_found_is_said_once_however_often_it_pauses() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["maps"]));
    l.fail(&a, "one", "fee for adults");
    l.quiet(&[&a]).await;
    let mut all = l.read(&a, 2);
    for n in 1..=3 {
        l.paused(&a, 2 * n, 12);
        l.goes_on(&a, 2 * n + 1).await;
        all += &l.read(&a, 2 * n + 1);
    }
    assert_eq!(all.matches("Nobody found yet").count(), 1, "{all}");
}

#[tokio::test]
async fn a_line_that_was_taken_back_brings_nobody_in() {
    let l = fee();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    stuck(&l, &[(&a, "one", "fee for adults"), (&c, "two", "fee for dogs")]).await;
    l.read(&b, 2);
    assert!(l.hive.with(|s| s.take_back("pB", &b, "the fee rule")));
    l.hive.with(|s| s.tidy(Instant::now()));
    assert_eq!(l.inbox(&b), "");
}

#[tokio::test]
async fn news_reaches_whoever_paused_while_others_went_on_in_its_room() {
    let l = lab(Script { rules: vec![("lock", "lock", true), ("dogs", "dogs", true)], ..Script::default() });
    let (a, c, _b) = (l.join("A", &["own"]), l.join("C", &["mine"]), l.join("B", &["the lock rule"]));
    stuck(&l, &[(&a, "one", "dogs, lock"), (&c, "two", "lock for cats")]).await;
    let same = Hit { card: a.clone(), kind: Kind::Stuck("p1".into()), text: "one: dogs, lock".into(), sure: true };
    l.hive.with(|s| s.gather(&c, "p1", &[same], Instant::now()));
    l.paused(&a, 2, 12);
    assert!(l.hive.with(|s| s.has_room(&a, "p1")), "C still needs it");
    let d = l.join("D", &["since Monday dogs are free"]);
    l.quiet(&[&d, &a, &c]).await;
    l.goes_on(&a, 3).await;
    has(&l.inbox(&a), &["since Monday dogs are free"]);
}

#[tokio::test]
async fn whoever_speaks_before_its_step_is_reported_still_gets_the_news() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.paused(&a, 2, 12);
    let c = l.join("C", &["the fee is 2 on Sundays"]);
    l.quiet(&[&a, &c]).await;
    l.say(&a, "r1", "I am back.");
    l.goes_on(&a, 3).await;
    has(&l.inbox(&a), &["the fee is 2 on Sundays"]);
}

#[tokio::test]
async fn whoever_only_asks_back_has_not_told_it_yet() {
    for (words, told) in [("Which shop do you test?", false), ("Sure. Which shop do you test?", false), ("It is 2 euros since May. Does that fit?", true)] {
        let l = fee();
        let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
        stuck(&l, &[(&a, "one", "fee for adults")]).await;
        l.read(&b, 2);
        l.say(&b, "r1", words);
        stuck(&l, &[(&c, "two", "fee for dogs")]).await;
        l.hive.with(|s| (s.close(&a, Instant::now()), s.tidy(Instant::now())));
        assert_eq!(l.inbox(&b).contains("room r2"), !told, "{words}");
    }
}

#[tokio::test]
async fn whoever_has_settled_its_problem_is_not_held_up_by_the_others() {
    let l = fee();
    let (a, b, c, d) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]), l.join("D", &["else"]));
    stuck(&l, &[(&a, "one", "fee same: dogs"), (&c, "two", "same: dogs"), (&d, "three", "fee for cats")]).await;
    l.read(&b, 2);
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "Only mine: a typo." }));
    for x in [&a, &c, &d] {
        l.read(x, 3);
    }
    l.say(&b, "r1", "2 euros since May");
    l.say(&d, "r2", "Do cats pay?");
    l.say(&b, "r2", "Cats pay nothing.");
    has(&l.inbox(&c), &["2 euros since May", "Cats pay nothing."]);
    let all = l.hive.with(|s| s.unread(&a));
    assert!(!all.iter().any(|m| m.own || m.text.contains("Cats pay nothing.")), "{all:?}");
    assert!(!l.hive.with(|s| s.has_news(&a)));
}

#[tokio::test]
async fn thanks_brings_nobody_in_but_a_question_does() {
    let l = fee();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.read(&b, 2);
    l.say(&b, "r1", "2 euros for everybody since May");
    stuck(&l, &[(&c, "two", "fee for dogs")]).await;
    has(&l.say(&c, "r2", "Thanks, that fits exactly."), &["SENT.", "nobody is asked"]);
    assert_eq!(l.inbox(&b), "");
    assert_eq!(l.say(&c, "r2", "Does it hold on Sundays?"), "SENT.");
    has(&l.inbox(&b), &["room r2", "Does it hold on Sundays?"]);
}

#[tokio::test]
async fn two_that_finish_together_do_not_wait_for_each_other_across_rooms() {
    let l = lab_with(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() }, Duration::from_secs(4));
    let (c, a, b) = (l.join_quiet("C", &["the age rule"]), l.join("A", &["own"]), l.join_quiet("B", &["the fee rule"]));
    // B is asked in the room of A. C has the same line on the table and hears B from there.
    for (x, name, text) in [(&a, "one", "fee for adults"), (&c, "two", "fee for dogs"), (&b, "three", "age is wrong")] {
        l.fail(x, name, text);
        l.quiet(&[x]).await;
    }
    for x in [&b, &c] {
        let mine: Vec<u64> = l.hive.with(|s| s.unread(x)).iter().filter(|m| m.own).map(|m| m.id).collect();
        l.hive.with(|s| s.progress(x, 2, false, &mine, Instant::now()));
    }
    let limit = Duration::from_secs(45);
    let (x, y) = tokio::join!(l.hive.last_look(&b, limit), l.hive.last_look(&c, limit));
    assert!(x.1.min(y.1) < Duration::from_secs(1), "nobody can answer while both wait: {:?}, {:?}", x.1, y.1);
}

#[tokio::test]
async fn nobody_hears_the_same_words_twice_when_rooms_become_one() {
    let l = fee();
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["mine"]));
    stuck(&l, &[(&a, "one", "fee for adults"), (&c, "two", "fee for dogs")]).await;
    l.read(&b, 2);
    l.say(&b, "r1", "2 euros since May");
    let mut heard = l.read(&a, 3);
    l.read(&c, 3);
    let same = Hit { card: a.clone(), kind: Kind::Stuck("p1".into()), text: "one: fee for adults".into(), sure: true };
    l.hive.with(|s| s.gather(&c, "p1", &[same], Instant::now()));
    heard += &l.inbox(&a);
    assert_eq!(heard.matches("2 euros since May").count(), 1, "{heard}");
}

#[tokio::test]
async fn news_from_the_first_minute_of_a_pause_is_not_missed() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    // The clock of the server has not ticked since.
    l.hive.with(|s| s.progress(&a, 2, true, &[], Instant::now() - A_LITTLE_TOO_LONG));
    let c = l.join("C", &["the fee is 2 on Sundays"]);
    l.quiet(&[&a, &c]).await;
    assert!(!l.inbox(&a).contains("Sundays"));
    l.goes_on(&a, 3).await;
    has(&l.inbox(&a), &["the fee is 2 on Sundays"]);
}

// ---- nothing is lost during a pause, and nobody is asked or told twice

/// B has told "2 euros" in r1, A and C have both heard it. Then A pauses, and C still needs its own room r2.
async fn paused_after_hearing() -> (Lab, String, String, String) {
    let (l, a, b, c) = both_wait_for_one(vec![("fee", "fee", true)]).await;
    l.read(&b, 2);
    l.say(&b, "r1", "2 euros since May");
    has(&l.read(&a, 3), &["2 euros since May"]);
    has(&l.read(&c, 3), &["2 euros since May"]);
    (l, a, b, c)
}

#[tokio::test]
async fn a_correction_during_a_pause_is_there_on_return() {
    let (l, a, b, c) = paused_after_hearing().await;
    l.paused(&a, 3, 12);
    let sent = l.say(&b, "r1", "Sorry, I was wrong: 3 euros");
    assert!(sent.starts_with("SENT"), "{sent}");
    has(&l.read(&c, 4), &["3 euros"]);
    l.goes_on(&a, 4).await;
    has(&l.inbox(&a), &["3 euros"]);
}

#[tokio::test]
async fn the_answer_to_its_own_question_during_a_pause_is_there_on_return() {
    let (l, a, b, _c) = paused_after_hearing().await;
    l.say(&a, "r1", "Does it hold on Sundays?");
    has(&l.read(&b, 3), &["Sundays"]);
    l.paused(&a, 3, 12);
    let sent = l.say(&b, "r1", "No, on Sundays it is free");
    assert!(sent.starts_with("SENT"), "{sent}");
    l.goes_on(&a, 4).await;
    has(&l.inbox(&a), &["on Sundays it is free"]);
}

#[tokio::test]
async fn a_correction_in_another_room_during_a_pause_is_there_on_return() {
    let (l, a, b, c) = paused_after_hearing().await;
    l.paused(&a, 3, 12);
    l.say(&c, "r2", "Is that with tax?");
    has(&l.read(&b, 3), &["with tax?"]);
    l.say(&b, "r2", "Sorry, I was wrong: 3 euros");
    l.goes_on(&a, 4).await;
    has(&l.inbox(&a), &["3 euros"]);
}

/// A paused with an open problem in r1. Meanwhile C runs into the same one.
async fn the_same_while_paused(l: &Lab) -> (String, String, String) {
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(l, &[(&a, "one", "fee same: dogs")]).await;
    l.read(&b, 2);
    l.paused(&a, 2, 12);
    has(&l.say(&b, "r1", "2 euros since May"), &["SENT.", "paused"]);
    let c = l.join("C", &["mine"]);
    l.fail(&c, "two", "fee same: dogs");
    l.quiet(&[&c]).await;
    (a, b, c)
}

#[tokio::test]
async fn the_same_problem_opens_the_resting_room_again() {
    let l = fee();
    let (a, b, c) = the_same_while_paused(&l).await;
    // No second room: C finds the first one with everything that was said there.
    has(&l.read(&c, 3), &["You are in room r1", "Said so far", "2 euros since May"]);
    assert_eq!(l.hive.with(|s| s.mine("pC"))["agents"][0]["rooms"].as_array().unwrap().len(), 1);
    l.goes_on(&a, 3).await;
    has(&l.read(&a, 4), &["[Hive, room r1]", "2 euros since May"]);
    l.read(&b, 3);
    // So whoever answers in the room it was told in is heard by everybody.
    assert_eq!(l.say(&a, "r1", "Does it hold on Sundays?"), "SENT.");
    has(&l.read(&b, 4), &["Sundays"]);
    has(&l.read(&c, 4), &["Sundays"]);
    // And settling there settles it, for whoever has settled it.
    has(&l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The check was outdated." })), &["SENT."]);
    assert!(l.hive.with(|s| s.asker(&a, &["p1".into()]).is_none() && s.has_room(&c, "p1")));
    has(&l.inbox(&c), &["settled it: The check was outdated."]);
}

#[tokio::test]
async fn a_resting_room_stays_closed_for_a_team_that_may_not_be_there() {
    let l = fee();
    l.hive.people.write().unwrap().set_meets("C", Some(["A".into()].into())).unwrap();
    let (a, b, c) = the_same_while_paused(&l).await;
    // B's team has spoken in it, and C may not meet that one.
    assert!(!l.inbox(&c).contains("room r1") && !l.inbox(&c).contains("2 euros"), "{}", l.inbox(&c));
    l.goes_on(&a, 3).await;
    has(&l.read(&a, 4), &["[Hive, room r1]", "2 euros since May"]);
    // The problem of A is still where it was told.
    l.read(&b, 3);
    assert_eq!(l.say(&a, "r1", "Does it hold on Sundays?"), "SENT.");
    has(&l.inbox(&b), &["Sundays"]);
    assert!(!l.inbox(&c).contains("Sundays"));
}

#[tokio::test]
async fn a_quiet_room_goes_on_when_somebody_speaks() {
    let l = fee();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    let _open = [l.hive.connect("pA", "client-A"), l.hive.connect("pB", "client-B")];
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.read(&b, 2);
    // A still works on it, but nobody has said anything for hours.
    l.hive.with(|s| s.tidy(Instant::now() + minutes(125)));
    assert!(!l.hive.with(|s| s.has_room(&a, "p1")));
    assert_eq!(l.say(&b, "r1", "2 euros since May"), "SENT.");
    has(&l.read(&a, 3), &["2 euros since May"]);
    l.hive.with(|s| s.tidy(Instant::now() + minutes(250)));
    assert_eq!(l.say(&a, "r1", "Does it hold on Sundays?"), "SENT.");
    has(&l.inbox(&b), &["Sundays"]);
}

#[tokio::test]
async fn an_unread_question_is_asked_again_when_the_same_problem_comes_up() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("adults", "every charge", true)], ..Script::default() });
    let (a, _b, e) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("D", &["every charge is doubled"]));
    stuck(&l, &[(&a, "adults", "fee same: dogs")]).await;
    has(&l.inbox(&e), &["You are in room r1"]);
    l.hive.with(|s| s.progress(&a, 2, true, &[], Instant::now() - A_LITTLE_TOO_LONG));
    l.hive.with(|s| s.tidy(Instant::now()));
    assert_eq!(l.inbox(&e), "");
    let c = l.join("C", &["mine"]);
    stuck(&l, &[(&c, "two", "fee same: dogs")]).await;
    l.goes_on(&a, 3).await;
    assert!(l.inbox(&e).contains("thought of you"), "D knows about the problem of A and is never asked: {:?}", l.inbox(&e));
}

#[tokio::test]
async fn a_resting_room_is_over_when_nobody_comes_back() {
    let l = fee();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.read(&b, 2);
    l.paused(&a, 2, 12);
    l.hive.with(|s| s.close(&a, Instant::now()));
    has(&l.say(&b, "r1", "2 euros since May"), &["NOT SENT"]);
}

#[tokio::test]
async fn a_lost_step_does_not_keep_the_room_closed() {
    let l = fee();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.read(&b, 2);
    l.paused(&a, 2, 12);
    // It goes on for one step, and the news of that step does not get through. The client sends the number along when it has finished.
    l.hive.moved(&a, 3, true, &[]);
    l.quiet(&[&a]).await;
    // Its person writes again.
    l.goes_on(&a, 4).await;
    assert!(l.hive.with(|s| s.has_room(&a, "p1")), "the room stays closed");
    l.say(&a, "r1", "Does it hold on Sundays?");
    has(&l.inbox(&b), &["Sundays"]);
}

#[tokio::test]
async fn whoever_was_away_for_a_few_minutes_still_hears_what_has_come() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    let stream = l.hive.connect("pA", "client-A");
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    drop(stream);
    // The laptop sleeps for three minutes.
    l.hive.with(|s| s.tidy(Instant::now() + minutes(3)));
    assert!(!l.hive.with(|s| s.session(&a).unwrap().online));
    let c = l.join("C", &["the fee is 2 on Sundays"]);
    l.quiet(&[&a, &c]).await;
    let _again = l.hive.connect("pA", "client-A");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["the fee is 2 on Sundays"]);
}

#[tokio::test]
async fn nobody_hears_the_same_words_twice_with_two_problems() {
    let l = lab(Script { rules: vec![("fee", "fee", true), ("age", "age", true)], ..Script::default() });
    let (a, b, _d) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("D", &["the age rule"]));
    stuck(&l, &[(&a, "one", "fee for adults"), (&a, "two", "fee by age")]).await;
    l.read(&b, 2);
    l.say(&b, "r1", "2 euros since May");
    let heard = l.inbox(&a);
    assert_eq!(heard.matches("2 euros since May").count(), 1, "{heard}");
}

#[tokio::test]
async fn a_colleague_who_is_away_is_asked_once_too() {
    let l = fee();
    let b = l.join("B", &["the fee rule"]);
    l.finish(&b, 2);
    for i in 0..5 {
        let x = l.join("C", &["mine"]);
        stuck(&l, &[(&x, &format!("check {i}"), &format!("fee number {i}"))]).await;
    }
    assert_eq!(l.inbox(&b).matches("thought of you").count(), 1);
}

#[tokio::test]
async fn a_question_that_nobody_knows_about_gets_one_word() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["maps"]));
    l.fail(&a, "one", "dogs about:dogs");
    l.quiet(&[&a]).await;
    has(&l.read(&a, 2), &["Nobody found yet"]);
    l.tool(&a, "hive_ask", json!({ "text": "Do dogs pay on Sundays? about:dogs" }));
    l.quiet(&[&a]).await;
    has(&l.read(&a, 3), &["Nobody online seems to know about your question yet."]);
    // Once is enough, also after a break.
    l.hive.with(|s| s.nobody(&a, &["p1".into(), "p2".into()]));
    assert_eq!(l.inbox(&a), "");
}

#[tokio::test]
async fn an_unread_answer_outlives_a_quiet_room() {
    let l = fee();
    let (a, c, b) = (l.join("A", &["own"]), l.join("C", &["mine"]), l.join("B", &["the fee rule"]));
    let _open = ["A", "B", "C"].map(|x| l.hive.connect(&format!("p{x}"), &format!("client-{x}")));
    stuck(&l, &[(&a, "one", "fee same: dogs"), (&c, "two", "same: dogs")]).await;
    l.read(&b, 2);
    l.paused(&a, 2, 12);
    l.say(&b, "r1", "2 euros since May");
    l.read(&c, 3);
    has(&l.inbox(&a), &["2 euros since May"]);
    // B has written its profile again in other words since, and C works on something else.
    l.tool(&b, "hive_profile", json!({ "working_on": "x", "learned": ["maps"] }));
    l.hive.with(|s| s.tidy(Instant::now() + minutes(125)));
    l.goes_on(&a, 3).await;
    has(&l.inbox(&a), &["2 euros since May"]);
}

#[tokio::test]
async fn a_laptop_closed_after_the_report_misses_nothing() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    let start = Instant::now();
    l.hive.with(|s| s.connected("pA", "client-A", true, start));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.hive.with(|s| {
        s.progress(&a, 2, true, &[], start);
        s.connected("pA", "client-A", false, start);
        s.tidy(start + minutes(3))
    });
    // Its connection is gone, so it is not compared with this.
    let c = l.join("C", &["the fee is 2 on Sundays"]);
    l.quiet(&[&a, &c]).await;
    assert!(!l.inbox(&a).contains("Sundays"));
    let found = l.hive.with(|s| {
        let later = start + minutes(60);
        s.tidy(later);
        s.connected("pA", "client-A", true, later);
        s.progress(&a, 3, false, &[], later);
        let what = s.goes_on_again(&a, later);
        assert!(what.open.is_empty());
        let (keys, since) = what.news.expect("something to look for");
        s.new_cards(&a, &keys, &[], since).iter().any(|x| x.id == c)
    });
    assert!(found, "nobody ever compares its problem with the profile of C");
}

#[tokio::test]
async fn what_a_colleague_says_on_return_reaches_everybody() {
    let l = fee();
    let b = l.join("B", &["the fee rule"]);
    l.finish(&b, 2);
    let mut all = vec![];
    for i in 0..3 {
        let x = l.join("C", &["mine"]);
        stuck(&l, &[(&x, &format!("check {i}"), &format!("fee number {i}"))]).await;
        all.push(x);
    }
    l.goes_on(&b, 3).await;
    l.read(&b, 4);
    l.say(&b, "r1", "2 euros for everybody since May");
    let heard = all.iter().filter(|x| l.inbox(x).contains("2 euros")).count();
    assert_eq!(heard, 3);
}

#[tokio::test]
async fn one_failed_search_on_return_leaves_nobody_out() {
    let l = fee();
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    let pause = |step| {
        l.hive.with(|s| s.progress(&a, step, true, &[], Instant::now() - A_LITTLE_TOO_LONG));
        l.hive.with(|s| s.tidy(Instant::now()))
    };
    pause(2);
    let c = l.join("C", &["the fee is 2 on Sundays"]);
    l.quiet(&[&a, &c]).await;
    // The model has too many requests just when A goes on.
    l.script.down.store(true, std::sync::atomic::Ordering::Relaxed);
    l.goes_on(&a, 3).await;
    l.script.down.store(false, std::sync::atomic::Ordering::Relaxed);
    // It works again, and A takes two more breaks.
    for n in 0..2 {
        pause(4 + 2 * n);
        l.goes_on(&a, 5 + 2 * n).await;
    }
    has(&l.inbox(&a), &["the fee is 2 on Sundays"]);
}

#[tokio::test]
async fn an_old_message_does_not_send_a_working_agent_to_sleep() {
    let l = fee();
    let a = l.join("A", &["own"]);
    l.hive.moved(&a, 6, false, &[]);
    // Sent before that, but it arrives later.
    l.hive.moved(&a, 5, true, &[]);
    assert_eq!(l.hive.with(|s| s.overview(None, "pA", Instant::now()))["teams"][0]["working"], 1);
}

#[tokio::test]
async fn what_is_taken_back_during_a_gap_is_said_on_return() {
    let l = fee();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    let asked = l.hive.with(|s| s.unread(&b))[0].id;
    // B's connection is gone while A settles its problem, so nobody can tell its program that the question is over.
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "a typo" }));
    let again = l.hive.with(|s| s.unread_of("pB", "client-B"));
    assert!(matches!(&again[..], [hive_server::swarm::Push::Drop { session, ids }] if *session == b && ids.contains(&asked)), "{again:?}");
}

#[tokio::test]
async fn an_unread_answer_outlives_an_old_problem() {
    let l = fee();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    let _open = [l.hive.connect("pA", "client-A"), l.hive.connect("pB", "client-B")];
    stuck(&l, &[(&a, "one", "fee for adults")]).await;
    l.read(&b, 2);
    l.say(&b, "r1", "2 euros since May");
    // Nobody looks for the problem any more, but A has not taken a step since.
    l.hive.with(|s| s.tidy(Instant::now() + minutes(8 * 60 + 5)));
    has(&l.inbox(&a), &["2 euros since May"]);
}

#[tokio::test]
async fn an_answer_found_alone_reaches_the_next_one() {
    let l = lab(Script { rules: vec![("late", "renamed", true)], ..Script::default() });
    let a = l.join("A", &["own"]);
    l.fail(&a, "Logo of the form", "404");
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Nobody found yet for: Logo of the form", "hive_solved", "the name of the check as the room"]);
    // There is no room, so the agent names the check. Capitals and quotation marks do not matter.
    has(&l.tool(&a, "hive_solved", json!({ "room": "\"logo of the form\"", "answer": "It was renamed to brand.svg on purpose." })), &["SENT"]);
    let b = l.join("B", &["other"]);
    l.fail(&b, "late logo", "404");
    l.quiet(&[&b]).await;
    has(&l.inbox(&b), &["Hive remembers from an earlier room", "Settled: It was renamed to brand.svg on purpose."]);
    // It is settled for the agent too, and the room has closed.
    let mine = l.hive.with(|s| s.mine("pA"));
    assert_eq!(mine["agents"][0]["problems"][0]["state"], "settled", "{mine}");
    has(&l.tool(&a, "hive_solved", json!({ "room": "logo of the form", "answer": "Again." })), &["NOT SENT"]);
}

#[tokio::test]
async fn a_question_that_nobody_could_answer_can_be_settled_too() {
    let l = lab(Script { rules: vec![("late", "Friday", true)], ..Script::default() });
    let a = l.join("A", &["own"]);
    l.tool(&a, "hive_ask", json!({ "text": "Until when is the port closed?" }));
    l.quiet(&[&a]).await;
    has(&l.inbox(&a), &["Nobody online seems to know", "hive_solved, room \"question\""]);
    has(&l.tool(&a, "hive_solved", json!({ "room": "question", "answer": "Until Friday." })), &["SENT"]);
    let b = l.join("B", &["other"]);
    l.fail(&b, "late port", "closed");
    l.quiet(&[&b]).await;
    has(&l.inbox(&b), &["Settled: Until Friday."]);
}

#[tokio::test]
async fn whoever_names_the_check_instead_of_its_room_settles_it_in_that_room() {
    let l = lab(Script { rules: vec![("fee", "fee", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee rule: 20"]));
    l.fail(&a, "fee", "x");
    l.quiet(&[&a]).await;
    l.read(&b, 1);
    has(&l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "The check is outdated." })), &["SENT"]);
    // A colleague has no problem of that name, so nothing is opened for it.
    has(&l.tool(&b, "hive_solved", json!({ "room": "fee", "answer": "y" })), &["NOT SENT"]);
    let mine = l.hive.with(|s| s.mine("pA"));
    assert_eq!((&mine["agents"][0]["problems"][0]["state"], mine["agents"][0]["rooms"].as_array().unwrap().len()), (&json!("settled"), 1), "{mine}");
}

#[tokio::test]
async fn a_finished_agent_is_asked_about_every_check_that_is_still_open() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true), ("door", "door", false)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule", "a door somewhere"]));
    let asked = || l.hive.with(|s| s.unsettled(&a));
    for (name, text) in [("fee is 50", "20"), ("door shuts", "open"), ("logo", "404")] {
        l.fail(&a, name, text)
    }
    l.tool(&a, "hive_ask", json!({ "text": "Who knows the logo?" }));
    l.quiet(&[&a]).await;
    assert!(asked().is_empty(), "without a helper there is nobody to ask");
    l.hive.with(|s| s.answers_quietly(&a));
    // One is in a room with a colleague, one has only a possible link, and nobody was found for the last one.
    assert_eq!(asked(), ["fee is 50", "door shuts", "logo"]);
    l.read(&b, 2);
    l.tool(&a, "hive_solved", json!({ "room": "fee is 50", "answer": "Outdated check." }));
    assert_eq!(asked(), ["door shuts", "logo"]);
}

#[tokio::test]
async fn two_own_checks_in_one_room_are_settled_one_by_one() {
    // The agent gives the name of the check, or the number of the room and an answer that names its check.
    for room in ["fee in Varna", "r1"] {
        let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
        let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
        l.fail(&a, "fee in Sofia", "20");
        l.fail(&a, "fee in Varna", "30");
        l.quiet(&[&a]).await;
        l.read(&b, 2);
        assert_eq!(l.problems("pA"), two("room", "r1"), "the same line explains both");
        has(&l.tool(&a, "hive_solved", json!({ "room": room, "answer": "Fee in Varna: raised on purpose." })), &["SENT"]);
        assert_eq!(l.problems("pA"), [("settled".into(), "r1".into()), ("room".into(), "r1".into())], "{room}");
        has(&l.tool(&a, "hive_solved", json!({ "room": "fee in Sofia", "answer": "A defect, reported." })), &["SENT"]);
        has(&l.hive.with(|s| s.answers(Some("A"))).to_string(), &["\"about\":\"fee in Varna: 30\"", "\"about\":\"fee in Sofia: 20\""]);
        assert_eq!(l.problems("pA"), two("settled", "-"), "nothing is open in it any more");
    }
}

#[tokio::test]
async fn whoever_settles_without_a_room_hears_which_problems_are_open() {
    let l = lab(Script::default());
    let a = l.join("A", &["own"]);
    l.fail(&a, "logo", "404");
    l.quiet(&[&a]).await;
    has(&l.tool(&a, "hive_solved", json!({ "room": "r9", "answer": "x" })), &["NOT SENT: you are not in that room", "name of the failing check", "logo"]);
    has(&l.tool(&a, "hive_solved", json!({ "room": "logo", "answer": " " })), &["NOT SENT: no answer"]);
    // Nothing was opened for an answer that was empty.
    assert_eq!(l.hive.with(|s| s.mine("pA"))["agents"][0]["rooms"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn an_answer_found_alone_stays_with_those_who_may_meet_its_team() {
    let l = lab(Script { rules: vec![("late", "renamed", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("A", Some(["C".to_string()].into())).unwrap();
    let a = l.join("A", &["own"]);
    l.fail(&a, "logo", "404");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_solved", json!({ "room": "logo", "answer": "It was renamed." }));
    let (b, c) = (l.join("B", &["other"]), l.join("C", &["other"]));
    l.fail(&b, "late logo", "404");
    l.fail(&c, "late logo", "404");
    l.quiet(&[&b, &c]).await;
    assert!(!l.inbox(&b).contains("renamed"));
    has(&l.inbox(&c), &["Settled: It was renamed."]);
}

#[tokio::test]
async fn what_a_separated_team_said_stays_there_in_an_answer_about_another_check() {
    // A meets both, B and C do not meet each other.
    let l = lab(Script { rules: vec![("fee", "fee rule", true), ("late", "Settled", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["fee rule: 20 euros"]));
    l.hive.with(|s| s.answers_quietly(&a));
    l.fail(&a, "fee", "50");
    l.fail(&a, "total", "70 instead of 100");
    l.quiet(&[&a]).await;
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Secret of B: the fee is 20 since the merger." }));
    l.read(&a, 2);
    // Settled in the room where B said it, it stays away from C.
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The fee is 20 since the merger." }));
    let c = l.join("C", &["other"]);
    l.fail(&c, "late fee", "x");
    l.quiet(&[&c]).await;
    assert!(!l.inbox(&c).contains("merger"), "{}", l.inbox(&c));
    // The same words about its other check, for which there was no room.
    assert_eq!(l.hive.with(|s| s.unsettled(&a)), ["total"]);
    l.tool(&a, "hive_solved", json!({ "room": "total", "answer": "It follows from the fee: B says it is 20 since the merger." }));
    l.fail(&c, "late total", "y");
    l.quiet(&[&c]).await;
    assert!(!l.inbox(&c).contains("merger"), "C reads: {}", l.inbox(&c));
}

#[tokio::test]
async fn the_answer_to_a_side_question_does_not_settle_the_check() {
    let l = lab(Script::default());
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["other"]));
    l.hive.with(|s| s.answers_quietly(&a));
    l.fail(&a, "total", "70 instead of 100 about:total");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_ask", json!({ "text": "Is the test system on version 5? about:total" }));
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_solved", json!({ "room": "question", "answer": "Yes, it is on version 5." }));
    assert_eq!(l.hive.with(|s| s.unsettled(&a)), ["total"], "the reason of the check is still open");
}

// ---- what the report of a finished agent says

#[tokio::test]
async fn late_help_still_arrives_after_the_report_was_kept() {
    for helper in [false, true] {
        let l = lab_with(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() }, Duration::from_millis(100));
        let (a, b) = (l.join_quiet("A", &["own"]), l.join("B", &["the fee rule"]));
        l.fail(&a, "fee", "20 instead of 50");
        l.quiet(&[&a]).await;
        l.read(&a, 2);
        // B is in the middle of a long test run and has not read it yet. A does not wait longer, and reports a defect.
        l.hive.last_look(&a, Duration::from_secs(45)).await;
        l.finish(&a, 2);
        for name in l.hive.with(|s| s.unsettled(&a)).iter().filter(|_| helper) {
            l.tool(&a, "hive_solved", json!({ "room": name, "answer": "A defect of the service: it charges 20 instead of 50.", "report": true }));
        }
        let said = l.tool(&b, "hive_say", json!({ "room": "r1", "text": "It is 20 on purpose since May." }));
        assert!(said.starts_with("SENT"), "helper asked: {helper}. {said}");
        has(&l.inbox(&a), &["on purpose since May"]);
    }
}

#[tokio::test]
async fn a_check_whose_side_question_was_settled_is_still_presented_right() {
    let l = lab(Script { rules: vec![("total", "total rule", true)], ..Script::default() });
    let (a, _c) = (l.join("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "total", "70 instead of 100 about:total");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_ask", json!({ "text": "Is the test system on version 5? about:total" }));
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.tool(&a, "hive_solved", json!({ "room": "question", "answer": "Yes, it is on version 5." }));
    let b = l.join("B", &["the total rule: 70 since May"]);
    l.quiet(&[&a, &b]).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    has(&l.inbox(&b), &["The problem there: total: 70 instead of 100"]);
}

#[tokio::test]
async fn the_check_of_a_side_question_is_searched_again_with_another_value() {
    for ask in [false, true] {
        let l = lab(Script::default());
        let (a, _c) = (l.join("A", &["own"]), l.join("C", &["other"]));
        l.fail(&a, "total", "70 instead of 100 about:total");
        l.quiet(&[&a]).await;
        if ask {
            l.tool(&a, "hive_ask", json!({ "text": "Is the test system on version 5? about:total" }));
            l.quiet(&[&a]).await;
            l.tool(&a, "hive_solved", json!({ "room": "question", "answer": "Yes, it is on version 5." }));
        }
        let again = l.hive.with(|s| s.failed(&a, &[("total".into(), "80 instead of 100 about:total".into())], Instant::now() + minutes(11)));
        assert_eq!(again.len(), 1, "with a side question: {ask}");
    }
}

#[tokio::test]
async fn what_a_separated_team_said_stays_there_if_the_other_check_has_a_room() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true), ("door", "a door", false), ("late", "Settled", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let (a, b, _d) = (l.join_quiet("A", &["own"]), l.join("B", &["fee rule: 20 euros"]), l.join("D", &["a door somewhere"]));
    l.fail(&a, "fee", "50");
    l.quiet(&[&a]).await;
    l.fail(&a, "door", "70 instead of 100");
    l.quiet(&[&a]).await;
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Secret of B: the fee is 20 since the merger." }));
    l.read(&a, 2);
    l.finish(&a, 2);
    assert_eq!(l.hive.with(|s| s.unsettled(&a)), ["fee", "door"]);
    l.tool(&a, "hive_solved", json!({ "room": "door", "answer": "It follows from the fee: B says it is 20 since the merger." }));
    let c = l.join("C", &["other"]);
    l.fail(&c, "late total", "y");
    l.quiet(&[&c]).await;
    assert!(!l.inbox(&c).contains("merger"), "C reads: {}", l.inbox(&c));
}

#[tokio::test]
async fn whoever_settles_one_of_two_hears_of_the_other() {
    let l = lab_with(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() }, Duration::from_secs(3));
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee in Sofia", "20");
    l.fail(&a, "fee in Varna", "30");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.read(&b, 2);
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Raised on purpose in May." }));
    l.read(&a, 3);
    let said = l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "Raised on purpose in May, for example the fee in Varna." }));
    let (news, _) = l.hive.last_look(&a, Duration::from_secs(45)).await;
    assert!(said.contains("Sofia") || news.iter().any(|m| m.text.contains("Not settled yet")), "nobody tells the agent that one is still open");
}

#[tokio::test]
async fn a_settled_check_in_an_answer_about_another_one_is_not_corrected() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee in Sofia", "20");
    l.fail(&a, "fee in Varna", "30");
    l.quiet(&[&a]).await;
    l.read(&b, 2);
    l.tool(&a, "hive_solved", json!({ "room": "fee in Sofia", "answer": "Raised to 20 on purpose in May." }));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "The same reason as for the fee in Sofia, but 30 here." }));
    has(&l.hive.with(|s| s.answers(None)).to_string(), &["Raised to 20 on purpose in May."]);
}

#[tokio::test]
async fn names_with_quotation_marks() {
    let l = lab(Script::default());
    let a = l.join_quiet("A", &["own"]);
    for name in ["shows \"Paid\"", "'total' is right", "`fee`"] {
        l.fail(&a, name, "404");
    }
    l.quiet(&[&a]).await;
    for name in l.hive.with(|s| s.unsettled(&a)) {
        has(&l.tool(&a, "hive_solved", json!({ "room": name, "answer": "Renamed on purpose." })), &["SENT."]);
    }
    assert!(l.hive.with(|s| s.unsettled(&a)).is_empty());
}

#[tokio::test]
async fn an_answer_after_two_teams_were_separated_stays_in_the_team() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true), ("late", "Settled", true)], ..Script::default() });
    let (a, _b) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee", "20");
    l.fail(&a, "logo", "404");
    l.quiet(&[&a]).await;
    l.hive.people.write().unwrap().set_meets("B", Some([].into())).unwrap();
    l.hive.rights_changed();
    l.tool(&a, "hive_solved", json!({ "room": "logo", "answer": "Renamed on purpose." }));
    let a2 = l.join("A", &["else"]);
    l.fail(&a2, "late logo", "404");
    l.quiet(&[&a2]).await;
    has(&l.inbox(&a2), &["Renamed on purpose."]);
}

#[tokio::test]
async fn a_link_that_an_agent_may_not_see_does_not_limit_its_answer() {
    // C and A are stuck on the same thing. C also got a possible link of D, and A may not meet D.
    let l = lab(Script { rules: vec![("date", "a date", false), ("late", "Settled", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("A", Some(["B".to_string(), "C".to_string()].into())).unwrap();
    let (c, _d) = (l.join("C", &["own"]), l.join("D", &["a date somewhere"]));
    l.fail(&c, "date", "x same:1");
    l.quiet(&[&c]).await;
    let a = l.join("A", &["mine"]);
    l.fail(&a, "day", "x same:1");
    l.fail(&a, "logo", "404");
    l.quiet(&[&a, &c]).await;
    l.tool(&a, "hive_solved", json!({ "room": "logo", "answer": "Renamed on purpose." }));
    let a2 = l.join("A", &["else"]);
    l.fail(&a2, "late logo", "404");
    l.quiet(&[&a2]).await;
    has(&l.inbox(&a2), &["Renamed on purpose."]);
}

#[tokio::test]
async fn a_question_after_the_check_was_settled_replaces_nothing() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b, c) = (l.join("A", &["own"]), l.join("B", &["the fee rule"]), l.join("C", &["other"]));
    l.fail(&a, "fee", "20 same:1");
    l.quiet(&[&a]).await;
    l.fail(&c, "price", "20 same:1");
    l.quiet(&[&c]).await;
    l.read(&b, 2);
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "Raised to 20 on purpose." }));
    l.tool(&a, "hive_ask", json!({ "text": "Who approves a fee?" }));
    l.quiet(&[&a]).await;
    let room = l.problems("pA")[0].1.clone();
    l.tool(&a, "hive_solved", json!({ "room": room, "answer": "The head of finance." }));
    has(&l.hive.with(|s| s.answers(None)).to_string(), &["Raised to 20 on purpose."]);
}

#[tokio::test]
async fn a_colleague_hears_one_reason_for_several_checks_once() {
    let l = lab(Script::default());
    let (a, c) = (l.join_quiet("A", &["own"]), l.join("C", &["other"]));
    l.fail(&c, "pay 799", "lock same: 1");
    l.quiet(&[&c]).await;
    for name in ["date for Sofia", "date for Varna", "date for Ruse", "date for Plovdiv"] {
        l.fail(&a, name, "lock same: 1");
        l.quiet(&[&a]).await;
    }
    l.read(&c, 2);
    l.finish(&a, 2);
    for name in l.hive.with(|s| s.unsettled(&a)) {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": "The lock was raised on purpose.", "report": true }));
    }
    let heard = l.inbox(&c);
    assert_eq!(heard.matches("settled it").count(), 1, "{heard}");
}

#[tokio::test]
async fn what_a_report_says_is_kept_and_its_check_stays_open() {
    let l = lab(Script { rules: vec![("late", "Settled", true)], ..Script::default() });
    let (a, c) = (l.join_quiet("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "fee", "20 instead of 50");
    l.quiet(&[&a]).await;
    l.finish(&a, 2);
    assert_eq!(l.hive.with(|s| s.unsettled(&a)), ["fee"]);
    let report = |answer: &str| l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": answer, "report": true }));
    has(&report("A defect: it charges 20 instead of 50."), &["SENT."]);
    // Hive knows something about it now, and it is not asked about again. Still, a colleague may know better.
    assert!(l.hive.with(|s| s.unsettled(&a)).is_empty());
    assert_eq!(l.hive.with(|s| s.open_checks(&a)), ["fee"]);
    assert_eq!(l.problems("pA"), vec![("settled".into(), "-".into())]);
    assert!(l.hive.with(|s| s.cards(&a, &[])).iter().all(|card| !format!("{card:?}").contains("A defect")), "its own words explain nothing to itself");
    l.fail(&c, "late fee", "20");
    l.quiet(&[&c]).await;
    has(&l.inbox(&c), &["A defect: it charges 20 instead of 50."]);
    // With another value the report no longer fits.
    l.fail(&a, "fee", "30 instead of 50");
    assert_eq!(l.hive.with(|s| s.unsettled(&a)), ["fee"]);
    // Only an open check of its own, never a question or the room of somebody else.
    for room in ["question", "r1", "late fee", ""] {
        has(&l.tool(&a, "hive_solved", json!({ "room": room, "answer": "x", "report": true })), &["NOT SENT"]);
    }
}

#[tokio::test]
async fn whoever_is_stuck_on_the_same_reads_what_the_report_says_and_the_room_stays_open() {
    let l = lab(Script::default());
    let (a, c) = (l.join_quiet("A", &["own"]), l.join("C", &["other"]));
    for (id, name) in [(&c, "pay 799"), (&a, "pay 650")] {
        l.fail(id, name, "lock same: 1");
        l.quiet(&[id]).await;
    }
    l.read(&c, 2);
    l.finish(&a, 2);
    l.tool(&a, "hive_solved", json!({ "room": "pay 650", "answer": "A second confirmation is missing.", "report": true }));
    has(&l.inbox(&c), &["A second confirmation is missing."]);
    has(&l.tool(&c, "hive_say", json!({ "room": "r1", "text": "No, it is on purpose since July." })), &["SENT"]);
    has(&l.inbox(&a), &["on purpose since July"]);
}

fn answers(l: &Lab) -> String {
    let all = l.hive.with(|s| s.answers(None));
    all["answers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| format!("{} => {}", a["about"].as_str().unwrap(), a["answer"].as_str().unwrap()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The person says "look again", the agent finds another cause and reports that. The value of the check is the same.
#[tokio::test]
async fn a_second_report_with_another_verdict_replaces_the_first() {
    let l = lab(Script { rules: vec![("late", "Settled", true)], ..Script::default() });
    let a = l.join_quiet("A", &["own"]);
    l.fail(&a, "fee", "20 instead of 50");
    l.quiet(&[&a]).await;
    l.finish(&a, 2);
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "A defect: it charges 20.", "report": true }));
    l.read(&a, 9);
    l.fail(&a, "fee", "20 instead of 50");
    l.finish(&a, 15);
    // This is what the plugin does with the list.
    for name in l.hive.with(|s| s.unsettled(&a)) {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": "Raised on purpose in May.", "report": true }));
    }
    let c = l.join("C", &["other"]);
    l.fail(&c, "late fee", "20");
    l.quiet(&[&c]).await;
    let heard = l.inbox(&c);
    assert!(!heard.contains("A defect"), "the first verdict is still told: {heard}");
}

/// Two checks of one room with a report each. Late help settles the room once.
#[tokio::test]
async fn settling_a_room_replaces_the_reports_about_its_checks() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true), ("late", "Settled", true)], ..Script::default() });
    let (a, b) = (l.join_quiet("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee for Sofia", "20 instead of 50 same: 1");
    l.quiet(&[&a]).await;
    l.fail(&a, "fee for Varna", "30 instead of 60 same: 1");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.finish(&a, 2);
    for name in l.hive.with(|s| s.unsettled(&a)) {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": "A defect of the service.", "report": true }));
    }
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "It is on purpose since May." }));
    l.tool(&a, "hive_solved", json!({ "room": "r1", "answer": "On purpose since May." }));
    let c = l.join("C", &["other"]);
    l.fail(&c, "late fee", "20");
    l.quiet(&[&c]).await;
    assert!(!answers(&l).contains("A defect"), "{}", answers(&l));
}

/// The same, but the value has changed between the report and the answer.
#[tokio::test]
async fn an_answer_replaces_the_report_about_an_older_value() {
    let l = lab(Script::default());
    let a = l.join_quiet("A", &["own"]);
    l.fail(&a, "fee", "20.01 instead of 50");
    l.quiet(&[&a]).await;
    l.finish(&a, 2);
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "A defect of the service.", "report": true }));
    l.read(&a, 4);
    l.fail(&a, "fee", "20.02 instead of 50");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "On purpose since May." }));
    assert!(!answers(&l).contains("A defect"), "{}", answers(&l));
}

/// A colleague of the same team has settled this check with the owner of the rule. The next one only writes in its report what it sees.
#[tokio::test]
async fn a_report_does_not_delete_what_a_colleague_has_settled() {
    let l = lab(Script { rules: vec![("late", "Settled", true)], ..Script::default() });
    let (a, a2) = (l.join("A", &["own"]), l.join_quiet("A", &["mine"]));
    l.fail(&a, "fee", "20 instead of 50");
    l.quiet(&[&a]).await;
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "On purpose since May, says the owner." }));
    l.fail(&a2, "fee", "20 instead of 50");
    l.quiet(&[&a2]).await;
    l.finish(&a2, 2);
    for name in l.hive.with(|s| s.unsettled(&a2)) {
        l.tool(&a2, "hive_solved", json!({ "room": name, "answer": "It charges 20 instead of 50.", "report": true }));
    }
    let c = l.join("C", &["other"]);
    l.fail(&c, "late fee", "20");
    l.quiet(&[&c]).await;
    has(&l.inbox(&c), &["On purpose since May, says the owner."]);
}

/// What A heard in another room may not reach C. C hears that once, not once for each check.
#[tokio::test]
async fn a_reason_that_has_to_stay_is_announced_once() {
    let l = lab(Script { rules: vec![("vat", "vat rule", true)], ..Script::default() });
    l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
    let (a, _b, c) = (l.join_quiet("A", &["own"]), l.join("B", &["the vat rule"]), l.join("C", &["other"]));
    l.fail(&a, "vat", "19");
    l.quiet(&[&a]).await;
    l.fail(&c, "pay 799", "lock same: 1");
    l.quiet(&[&c]).await;
    for name in ["date for Sofia", "date for Varna", "date for Ruse", "date for Plovdiv"] {
        l.fail(&a, name, "lock same: 1");
        l.quiet(&[&a]).await;
    }
    l.read(&c, 2);
    l.finish(&a, 2);
    for name in l.hive.with(|s| s.unsettled(&a)).iter().filter(|n| n.starts_with("date")) {
        l.tool(&a, "hive_solved", json!({ "room": name, "answer": "The lock was raised on purpose.", "report": true }));
    }
    let heard = l.inbox(&c);
    assert_eq!(heard.matches("settled it").count(), 1, "{heard}");
}

/// First this, then that, then this again: the last word counts for whoever is stuck on the same.
#[tokio::test]
async fn whoever_goes_back_to_its_first_answer_is_heard() {
    let l = lab(Script::default());
    let (a, c) = (l.join_quiet("A", &["own"]), l.join("C", &["other"]));
    for (id, name) in [(&c, "pay 799"), (&a, "pay 650")] {
        l.fail(id, name, "lock same: 1");
        l.quiet(&[id]).await;
    }
    l.read(&c, 2);
    for (room, answer) in [("pay 650", "A defect."), ("r1", "On purpose since May."), ("pay 650", "A defect.")] {
        l.tool(&a, "hive_solved", json!({ "room": room, "answer": answer }));
    }
    let heard = l.inbox(&c);
    assert!(heard.trim_end().ends_with("A defect."), "{heard}");
}

/// Its own report is no answer to what a colleague has asked it.
#[tokio::test]
async fn a_report_is_no_answer_to_a_question() {
    let l = lab(Script::default());
    let (a, c) = (l.join_quiet("A", &["own"]), l.join("C", &["other"]));
    for (id, name) in [(&c, "pay 799"), (&a, "pay 650")] {
        l.fail(id, name, "lock same: 1");
        l.quiet(&[id]).await;
    }
    l.read(&a, 2);
    l.finish(&a, 2);
    l.tool(&c, "hive_say", json!({ "room": "r1", "text": "Which version do you test?" }));
    assert!(l.hive.with(|s| s.worth_waiting(&c)), "before");
    l.tool(&a, "hive_solved", json!({ "room": "pay 650", "answer": "A second confirmation is missing.", "report": true }));
    assert!(l.hive.with(|s| s.worth_waiting(&c)), "C no longer waits, although nobody has answered");
}

/// Help has arrived for a check with a report.
#[tokio::test]
async fn the_monitor_shows_the_room_of_a_check_with_a_report() {
    let l = lab(Script { rules: vec![("fee", "fee rule", true)], ..Script::default() });
    let (a, b) = (l.join_quiet("A", &["own"]), l.join("B", &["the fee rule"]));
    l.fail(&a, "fee", "20");
    l.quiet(&[&a]).await;
    l.read(&a, 2);
    l.finish(&a, 2);
    l.tool(&a, "hive_solved", json!({ "room": "fee", "answer": "A defect.", "report": true }));
    l.tool(&b, "hive_say", json!({ "room": "r1", "text": "It is on purpose since May." }));
    assert_eq!(l.problems("pA")[0].0, "room");
}

/// Heard from B, separated from C. Expected to hold, also when the rights change after it was heard and when B has left.
#[tokio::test]
async fn a_report_does_not_carry_words_to_separated_teams() {
    for later in [false, true] {
        let l = lab(Script { rules: vec![("vat", "vat rule", true), ("late", "Settled", true)], ..Script::default() });
        let apart = || l.hive.people.write().unwrap().set_meets("B", Some(["A".to_string()].into())).unwrap();
        if !later {
            apart()
        }
        let (a, b) = (l.join_quiet("A", &["own"]), l.join("B", &["the vat rule"]));
        l.fail(&a, "vat", "19");
        l.quiet(&[&a]).await;
        l.tool(&b, "hive_say", json!({ "room": "r1", "text": "Secret: 7 since May." }));
        l.fail(&a, "total", "70");
        l.quiet(&[&a]).await;
        l.hive.with(|s| s.close(&b, Instant::now()));
        if later {
            apart();
            l.hive.rights_changed();
        }
        l.finish(&a, 2);
        for name in l.hive.with(|s| s.unsettled(&a)) {
            has(&l.tool(&a, "hive_solved", json!({ "room": name, "answer": "Secret: 7 since May.", "report": true })), &["SENT"]);
        }
        let (c, a2, b2) = (l.join("C", &["other"]), l.join("A", &["mine"]), l.join("B", &["mine"]));
        for id in [&c, &a2, &b2] {
            l.fail(id, "late", "1");
            l.quiet(&[id]).await;
        }
        assert!(!l.inbox(&c).contains("Secret"), "{later}: {}", l.inbox(&c));
        has(&l.inbox(&a2), &["Secret"]);
    }
}

/// A report never opens a room, invites nobody and does not end the invitation of a helper.
#[tokio::test]
async fn reports_open_no_room_and_are_limited() {
    let l = lab(Script::default());
    let (a, c) = (l.join_quiet("A", &["own"]), l.join("C", &["other"]));
    l.fail(&a, "İstanbul \"fee\" [x]", "20");
    l.quiet(&[&a]).await;
    l.finish(&a, 2);
    let name = l.hive.with(|s| s.unsettled(&a)).remove(0);
    let mut sent = 0;
    for _ in 0..40 {
        sent += u32::from(l.tool(&a, "hive_solved", json!({ "room": name, "answer": "İ\u{1F600} \u{0130}".repeat(400), "report": true })).starts_with("SENT"));
    }
    let all = l.hive.with(|s| s.overview(None, "pA", Instant::now()));
    assert_eq!((sent, all["rooms"].as_array().unwrap().len(), l.inbox(&c)), (30, 0, String::new()));
    assert_eq!(l.hive.with(|s| s.answers(None))["answers"].as_array().unwrap().len(), 1);
}
