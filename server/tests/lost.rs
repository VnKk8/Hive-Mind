//! Random hours: what a colleague says in the room of a problem reaches whoever has the problem, once.
//! `HOURS=5000 cargo test --release --test lost` runs more of them, `HOUR=17 SHOW=1` shows one.
use hive_server::{
    people::People,
    search::{Card, Hit, Kind},
    swarm::{Return, Swarm},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}
const TEAMS: [&str; 4] = ["A", "B", "C", "D"];

/// Agent and check.
type Problem = (String, String);
/// Text, from, room, who has to hear it.
type Said = (String, String, String, Vec<Problem>);

struct Hour {
    s: Swarm,
    start: Instant,
    now: Instant,
    ids: Vec<String>,
    steps: BTreeMap<String, u64>,
    idle: BTreeSet<String>,
    /// Everything an agent has read, message by message.
    read: BTreeMap<String, Vec<String>>,
    /// Problem -> group, open or not, and the last room it was in.
    problems: BTreeMap<Problem, (String, bool, String)>,
    said: Vec<Said>,
    log: Vec<String>,
    /// Programs that hold a connection for messages.
    up: BTreeSet<usize>,
}

impl Hour {
    fn hits(&self, me: &str, key: &str, cards: &[Card]) -> Vec<Hit> {
        let Some(a) = self.s.asker(me, &[key.into()]) else { return vec![] };
        let text = &a.troubles[0].text;
        let mut hits = vec![];
        for c in cards {
            for l in &c.learned {
                if l.split_whitespace().next().is_some_and(|g| text.contains(g)) {
                    hits.push(Hit { card: c.id.clone(), kind: Kind::Knows, text: l.clone(), sure: true })
                }
            }
            for o in &c.stuck {
                if text.split_once("same:").is_some_and(|x| o.text.split_once("same:").is_some_and(|y| x.1 == y.1)) {
                    hits.push(Hit { card: c.id.clone(), kind: Kind::Stuck(o.key.clone()), text: o.text.clone(), sure: true })
                }
            }
        }
        hits
    }
    fn everybody(&mut self, me: &str, keys: &[String]) {
        for k in keys {
            let hits = self.hits(me, k, &self.s.cards(me, &[]));
            self.s.gather(me, k, &hits, self.now);
        }
        self.s.settle_in(me, keys);
        self.s.nobody(me, keys)
    }
    fn back(&mut self, me: &str, what: Return) {
        if let Some((keys, since)) = what.news {
            for k in &keys {
                let hits = self.hits(me, k, &self.s.new_cards(me, &keys, &[], since));
                self.s.gather(me, k, &hits, self.now)
            }
        }
        self.everybody(me, &what.open)
    }
    fn note(&mut self, what: String) {
        self.log.push(format!("{:5} s  {what}", (self.now - self.start).as_secs()))
    }
    /// Every call of its program is a sign of life.
    fn contact(&mut self, me: &str) {
        if self.s.here(me, self.now) {
            let what = self.s.is_back(me, self.now);
            self.back(me, what)
        }
    }
    /// The connection for messages breaks, or is back.
    fn line(&mut self, i: usize) {
        let up = !self.up.remove(&i);
        if up {
            self.up.insert(i);
        }
        self.note(format!("{} {}", self.ids[i], if up { "is connected" } else { "loses the connection" }));
        for id in self.s.connected(&format!("p{}", TEAMS[i % 4]), &format!("pc{i}"), up, self.now) {
            let what = self.s.is_back(&id, self.now);
            self.back(&id, what)
        }
    }
    fn go_on(&mut self, me: &str) {
        self.contact(me);
        let away = !self.s.is_around(me, self.now);
        self.idle.remove(me);
        let all = self.s.unread(me);
        *self.steps.get_mut(me).unwrap() += 1;
        self.read.get_mut(me).unwrap().extend(all.iter().map(|m| format!("{} {}", if m.own { "own" } else { "   " }, m.text)));
        self.s.progress(me, self.steps[me], false, &all.iter().map(|m| m.id).collect::<Vec<_>>(), self.now);
        if away && self.s.is_around(me, self.now) {
            let what = self.s.goes_on_again(me, self.now);
            self.back(me, what)
        }
    }
    fn look(&mut self) {
        for _ in self.s.outgoing() {}
        for person in TEAMS {
            let all = self.s.mine(&format!("p{person}"));
            for a in all["agents"].as_array().unwrap() {
                let id = a["id"].as_str().unwrap();
                for p in a["problems"].as_array().unwrap() {
                    if let (Some(room), Some(x)) = (p["room"].as_str(), self.problems.get_mut(&(id.into(), p["name"].as_str().unwrap().into()))) {
                        x.2 = room.into()
                    }
                }
            }
        }
    }
    fn rooms_of(&self, me: &str) -> Vec<String> {
        let heard = self.read[me].join("\n");
        let mut rooms: Vec<String> =
            (1..30).map(|i| format!("r{i}")).filter(|r| heard.contains(&format!("room {r} ")) || heard.contains(&format!("room {r}]"))).collect();
        rooms.reverse();
        rooms
    }
}

fn hour(seed: u64) -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut people = People::open(dir.path()).unwrap();
    for t in TEAMS {
        people.add_team(t).unwrap();
        people.add_person(&format!("p{t}"), t, t == "A").unwrap();
    }
    let s = Swarm::new(Arc::new(RwLock::new(people)), Duration::from_secs(36000));
    let mut h = Hour {
        s,
        start: Instant::now(),
        now: Instant::now(),
        ids: vec![],
        steps: BTreeMap::new(),
        idle: BTreeSet::new(),
        read: BTreeMap::new(),
        problems: BTreeMap::new(),
        said: vec![],
        log: vec![],
        up: BTreeSet::new(),
    };
    let mut d = Dice(seed * 7919 + 13);
    let knows: [&[&str]; 6] = [&["g0 rule of S1"], &["g0 rule of S2", "g1 rule of S2"], &["g1 rule of S3"], &["nothing"], &["nothing"], &["nothing"]];
    for (i, k) in knows.iter().enumerate() {
        let team = TEAMS[i % 4];
        let id = h.s.open(&format!("p{team}"), &format!("pc{i}"), "x", "test", h.now).unwrap();
        h.s.profile(&id, "w", &k.iter().map(|x| x.to_string()).collect::<Vec<_>>()).unwrap();
        if d.roll(2) == 0 {
            h.s.answers_quietly(&id)
        }
        h.s.progress(&id, 1, false, &[], h.now);
        h.steps.insert(id.clone(), 1);
        h.read.insert(id.clone(), vec![]);
        h.ids.push(id);
        if d.roll(3) > 0 {
            h.line(i)
        }
    }
    for n in 0..45usize {
        // After eight hours nobody looks for a problem any more.
        if h.now - h.start > Duration::from_secs(8 * 3600 - 4000) {
            break;
        }
        h.now += Duration::from_secs([5, 5, 30, 30, 120, 120, 400, 400, 400, 4000][d.roll(10)]);
        let me = h.ids[d.roll(6)].clone();
        match d.roll(13) {
            0 | 1 => {
                let who = h.ids[3 + d.roll(3)].clone();
                h.go_on(&who);
                let (name, text) = (format!("check{n}"), format!("g{} same:{}", d.roll(2), d.roll(5)));
                h.note(format!("{who} fails {name} {text}"));
                let keys = h.s.failed(&who, &[(name.clone(), text.clone())], h.now);
                h.problems.insert((who.clone(), name), (text, true, String::new()));
                h.everybody(&who, &keys)
            }
            2..=4 => {
                h.go_on(&me);
                h.note(format!("{me} goes on"))
            }
            5 | 6 => {
                h.go_on(&me);
                h.idle.insert(me.clone());
                let step = h.steps[&me];
                h.s.progress(&me, step, true, &[], h.now);
                h.note(format!("{me} finishes"))
            }
            7..=9 => {
                // Helpers speak where they were asked, also while they are idle, like their helper does.
                let who = h.ids[d.roll(3)].clone();
                let rooms = h.rooms_of(&who);
                if rooms.is_empty() {
                    continue;
                }
                let room = rooms[d.roll(rooms.len())].clone();
                let text = format!("word{n}x by {who} is the fact that matters here{}", if d.roll(4) == 0 { ", right?" } else { "" });
                h.contact(&who);
                h.look();
                let answer = h.s.say(&who, &room, &text, h.now);
                h.note(format!("{who} says word{n}x in {room}: {answer:?}"));
                if answer.is_ok() {
                    let need: Vec<_> = h.problems.iter().filter(|(_, p)| p.1 && p.2 == room).map(|(k, _)| k.clone()).collect();
                    h.said.push((format!("word{n}x"), who, room, need))
                }
            }
            10 => {
                // An asker writes or settles in a room it knows of.
                let who = h.ids[3 + d.roll(3)].clone();
                h.go_on(&who);
                let rooms = h.rooms_of(&who);
                if rooms.is_empty() {
                    continue;
                }
                let room = rooms[d.roll(rooms.len())].clone();
                if d.roll(4) == 0 {
                    h.look();
                    let done = h.s.solved(&who, &room, &format!("answer {n}"), h.now);
                    h.note(format!("{who} settles in {room}: {done:?}"));
                    let open: BTreeSet<String> =
                        h.s.asker(&who, &(1..60).map(|i| format!("p{i}")).collect::<Vec<_>>())
                            .into_iter()
                            .flat_map(|a| a.troubles)
                            .map(|t| t.text.split(':').next().unwrap().to_string())
                            .collect();
                    for (_, p) in h.problems.iter_mut().filter(|(k, _)| k.0 == who && !open.contains(&k.1)) {
                        p.1 = false
                    }
                } else {
                    let done = h.s.say(&who, &room, &format!("ask{n}x really?"), h.now);
                    h.note(format!("{who} asks ask{n}x in {room}: {done:?}"));
                    if done.as_ref().is_ok_and(|t| t == "SENT.") {
                        let heard = h.ids.iter().filter(|i| **i != who).any(|i| h.s.unread(i).iter().any(|m| m.text.contains(&format!("ask{n}x"))));
                        if !heard {
                            return Err(format!("nobody hears ask{n}x\n{}", h.log.join("\n")));
                        }
                    }
                }
            }
            11 => h.line(d.roll(6)),
            _ => {}
        }
        // The server does this all the time.
        h.s.tidy(h.now);
        h.look();
    }
    // Everybody comes back in the end.
    if std::env::var("SHOW").is_ok() {
        eprintln!("{}", h.log.join("\n"))
    }
    for _ in 0..2 {
        for me in h.ids.clone() {
            h.go_on(&me)
        }
    }
    if std::env::var("SHOW").is_ok() {
        for (who, all) in &h.read {
            eprintln!("== {who}\n{}", all.join("\n"))
        }
    }
    for (word, from, room, need) in &h.said {
        for (who, name) in need {
            let p = &h.problems[&(who.clone(), name.clone())];
            let heard = h.read[who].iter().filter(|t| t.contains(&format!("{word} "))).collect::<Vec<_>>();
            if p.1 && heard.is_empty() {
                return Err(format!("LOST: {who} ({name}) never hears {word} of {from} in {room}\n{}", h.log.join("\n")));
            }
            let direct = heard.iter().filter(|t| !t.contains("Said so far") && !t.contains("Said there")).count();
            if direct > 1 {
                return Err(format!("TWICE: {who} hears {word} {direct} times: {heard:#?}\n{}", h.log.join("\n")));
            }
        }
    }
    Ok(())
}

#[test]
fn what_is_said_is_heard_once() {
    let hours: u64 = std::env::var("HOURS").ok().and_then(|x| x.parse().ok()).unwrap_or(100);
    let mut wrong: BTreeMap<String, (u32, String)> = BTreeMap::new();
    let only: Option<u64> = std::env::var("HOUR").ok().and_then(|x| x.parse().ok());
    for seed in only.map_or(1..=hours, |h| h..=h) {
        if let Err(e) = hour(seed) {
            let kind = e.split_whitespace().next().unwrap().to_string();
            let x = wrong.entry(kind).or_insert((0, format!("hour {seed}: {e}")));
            x.0 += 1;
            if e.len() < x.1.len() {
                x.1 = format!("hour {seed}: {e}")
            }
        }
    }
    let text = wrong.values().map(|(n, e)| format!("{n} of {hours}, for example {e}")).collect::<Vec<_>>().join("\n\n");
    assert!(wrong.is_empty(), "{text}");
}
