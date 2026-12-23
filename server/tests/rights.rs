//! Thousands of random days: whatever happens, nobody reads words of a team it may not meet.
use hive_server::{
    people::People,
    search::{Hit, Kind},
    swarm::{Push, Swarm},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

const TEAMS: [&str; 5] = ["A", "B", "C", "D", "E"];

/// Always the same numbers for the same seed, so that every failure can be repeated.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Every text names the teams whose words are in it, like "qAq".
fn teams_in(text: &str) -> BTreeSet<&'static str> {
    TEAMS.into_iter().filter(|t| text.contains(&format!("q{t}q"))).collect()
}

struct Day {
    swarm: Swarm,
    dice: Dice,
    now: Instant,
    agents: Vec<(String, &'static str)>,
    /// What each agent has read in each room. It may quote all of that there. Possible links are left out: they may come from
    /// two teams that are kept apart, and whoever may meet both sees both.
    read: BTreeMap<(String, String), BTreeSet<&'static str>>,
}

impl Day {
    /// Random hits, as a very bad model would find them.
    fn search(&mut self, me: &str, keys: &[String]) {
        for key in keys {
            let cards = self.swarm.cards(me, &[]);
            if cards.is_empty() {
                return;
            }
            let mut hits = vec![];
            for _ in 0..=self.dice.roll(4) {
                let c = &cards[self.dice.roll(cards.len())];
                if !c.stuck.is_empty() && self.dice.roll(3) == 0 {
                    let t = &c.stuck[self.dice.roll(c.stuck.len())];
                    hits.push(Hit { card: c.id.clone(), kind: Kind::Stuck(t.key.clone()), text: t.text.clone(), sure: true })
                } else if !c.learned.is_empty() {
                    let text = c.learned[self.dice.roll(c.learned.len())].clone();
                    hits.push(Hit { card: c.id.clone(), kind: Kind::Knows, text, sure: self.dice.roll(4) > 0 })
                }
            }
            let (sure, maybe): (Vec<_>, Vec<_>) = hits.into_iter().partition(|h| h.sure);
            self.swarm.gather(me, key, &sure, self.now);
            self.swarm.hint(me, key, &maybe, self.now);
            self.swarm.settle_in(me, std::slice::from_ref(key))
        }
    }

    /// Something that quotes everything the agent has read in the room, for a room it can still write to.
    fn write(&mut self, me: &str, team: &str, mut send: impl FnMut(&mut Swarm, &str, &str) -> bool) {
        let first = self.dice.roll(30);
        for i in 0..30 {
            let room = format!("r{}", (first + i) % 30 + 1);
            let quotes: String = self.read.get(&(me.into(), room.clone())).into_iter().flatten().map(|t| format!("q{t}q ")).collect();
            let end = if self.dice.roll(3) == 0 { "?" } else { "" };
            if send(&mut self.swarm, &room, &format!("q{team}q {quotes}number {first}{end}")) {
                return;
            }
        }
    }
}

#[test]
fn nobody_reads_words_of_a_team_it_may_not_meet() {
    let days: u64 = std::env::var("DAYS").ok().and_then(|x| x.parse().ok()).unwrap_or(100);
    let mut read = 0;
    for seed in 1..=days {
        let dir = tempfile::tempdir().unwrap();
        let mut people = People::open(dir.path()).unwrap();
        for t in TEAMS {
            people.add_team(t).unwrap();
            people.add_person(&format!("p{t}"), t, false).unwrap();
        }
        let people = Arc::new(RwLock::new(people));
        let swarm = Swarm::new(people.clone(), Duration::from_secs(3600));
        let mut day = Day { swarm, dice: Dice(seed * 7919 + 13), now: Instant::now(), agents: vec![], read: BTreeMap::new() };
        for team in TEAMS.into_iter().chain(TEAMS) {
            let id = day.swarm.open(&format!("p{team}"), "pc", "x", "test", day.now).unwrap();
            day.swarm.profile(&id, "w", &[format!("q{team}q one"), format!("q{team}q two")]).unwrap();
            if day.dice.roll(2) == 0 {
                day.swarm.answers_quietly(&id)
            }
            day.swarm.progress(&id, 1, false, &[], day.now);
            day.agents.push((id, team))
        }
        for step in 0..60u64 {
            day.now += Duration::from_secs(day.dice.roll(300) as u64);
            let now = day.now;
            let (me, team) = day.agents[day.dice.roll(day.agents.len())].clone();
            match day.dice.roll(15) {
                0 => {
                    let some = [0; 3].map(|_| TEAMS[day.dice.roll(5)].to_string());
                    let meets = (day.dice.roll(4) > 0).then(|| some.into());
                    people.write().unwrap().set_meets(TEAMS[day.dice.roll(5)], meets).unwrap();
                    day.swarm.rights_changed(now)
                }
                1..=3 => {
                    let keys = day.swarm.failed(&me, &[(format!("check {step}"), format!("q{team}q {step}"))], now);
                    day.search(&me, &keys)
                }
                4 => {
                    let Ok(key) = day.swarm.ask(&me, &format!("q{team}q {step}?"), now) else { continue };
                    if day.dice.roll(2) == 0
                        && let Some((_, open)) = day.swarm.may_be_about(&me, &key)
                    {
                        let other = open[day.dice.roll(open.len())].0.clone();
                        day.swarm.is_about(&me, &key, &other, now)
                    }
                    day.search(&me, &[key])
                }
                5 => {
                    // Somebody new knows something about an old problem.
                    let keys: Vec<String> = (1..12).map(|i| format!("p{i}")).collect();
                    let open: Vec<String> = day.swarm.asker(&me, &keys).into_iter().flat_map(|a| a.troubles).map(|t| t.key).collect();
                    day.search(&me, &open)
                }
                6..=10 => day.write(&me, team, |s, room, text| s.say(&me, room, text, now).is_ok()),
                11 => day.write(&me, team, |s, room, text| s.solved(&me, room, text, now).is_ok()),
                12 | 13 => {
                    let (rests, all) = (day.dice.roll(2) == 0, day.swarm.unread(&me).iter().map(|m| m.id).collect::<Vec<_>>());
                    day.swarm.progress(&me, step + 2, rests, &all, now);
                    if !rests {
                        day.swarm.goes_on_again(&me, now);
                    }
                }
                _ => day.swarm.tidy(now),
            }
            for (person, _, push) in day.swarm.outgoing() {
                let Push::Message { session, message } = push else { continue };
                read += 1;
                for t in teams_in(&message.text) {
                    assert!(people.read().unwrap().may_meet(&person[1..], t), "day {seed}, step {step}: {person} reads words of {t}: {}", message.text);
                    if let Some(room) = message.room.as_ref().filter(|_| !message.text.contains("ossible link")) {
                        day.read.entry((session.clone(), room.clone())).or_default().insert(t);
                    }
                }
            }
        }
    }
    assert!(read > 20 * days, "only {read} messages, so this has shown nothing");
}
