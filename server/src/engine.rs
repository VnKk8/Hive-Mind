//! Searching, talking and waiting around the rules in `swarm`.
use crate::{
    config::Knowledge,
    knowledge::{self, Entry, Fault, NewEntry, Proof},
    llm::Look,
    people::People,
    search::{Asker, Card, Hit, Hits, Search, Trouble, Turn, Verdict, likely_first},
    swarm::{Kept, Message, Push, Return, Since, Swarm, ToKeep},
};
use futures::FutureExt;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, mpsc};

pub const LAST_LOOK: Duration = Duration::from_secs(45);
pub const TOOLS: [&str; 4] = ["hive_profile", "hive_ask", "hive_say", "hive_solved"];
const QUICK: usize = 4;
const THOROUGH: usize = 7;
/// Of so many agents who most likely know it, the answers count as soon as they are there. All the others are asked about at the same time.
const LIKELY: usize = 12;
/// The longest quote that the knowledge base takes.
const QUOTE: usize = 300;

type Streams = HashMap<(String, String), (u64, mpsc::Sender<Push>)>;

pub struct Hive {
    swarm: Mutex<Swarm>,
    pub people: Arc<RwLock<People>>,
    search: Arc<dyn Search>,
    /// Not set unless somebody connects one.
    pub knowledge: knowledge::Client,
    keeping: tokio::sync::Mutex<()>,
    streams: Mutex<Streams>,
    streams_opened: std::sync::atomic::AtomicU64,
    changed: Notify,
    last_look: Duration,
}

/// Counts a last look, also if the client gives up on it.
struct Looking<'a>(&'a Hive, &'a str);
impl<'a> Looking<'a> {
    fn new(hive: &'a Hive, me: &'a str) -> Self {
        hive.with(|s| s.looks(me, true));
        Self(hive, me)
    }
}
impl Drop for Looking<'_> {
    fn drop(&mut self) {
        self.0.with(|s| s.looks(self.1, false))
    }
}

/// What the problems of an agent are held against.
#[derive(Clone, Copy)]
enum Against {
    Everybody,
    /// Everybody else was asked before.
    KnowledgeBase,
    /// Only what has come since this moment.
    New(Since),
}

/// Counts a running search, also if it ends early.
pub struct Running(Arc<Hive>, String);
impl Drop for Running {
    fn drop(&mut self) {
        self.0.with(|s| s.search_ended(&self.1))
    }
}

impl Hive {
    pub fn new(people: People, search: Arc<dyn Search>, keep_profiles: Duration, last_look: Duration) -> Arc<Self> {
        let people = Arc::new(RwLock::new(people));
        Arc::new(Self {
            swarm: Mutex::new(Swarm::new(people.clone(), keep_profiles)),
            people,
            search,
            knowledge: knowledge::Client::new(None),
            keeping: Default::default(),
            streams: Mutex::default(),
            streams_opened: 0.into(),
            changed: Notify::new(),
            last_look,
        })
    }

    /// One short look at the state. Whatever it says to somebody goes out right after.
    pub fn with<R>(&self, f: impl FnOnce(&mut Swarm) -> R) -> R {
        let (result, out) = {
            let mut s = self.swarm.lock().unwrap();
            let r = f(&mut s);
            (r, s.outgoing())
        };
        if !out.is_empty() {
            let mut streams = self.streams.lock().unwrap();
            for (person, client, push) in out {
                let to = (person, client);
                // A client that does not keep up loses the connection. It comes back and gets everything it has not read.
                if streams.get(&to).is_some_and(|(_, tx)| tx.try_send(push).is_err()) {
                    streams.remove(&to);
                }
            }
        }
        self.changed.notify_waiters();
        result
    }

    // ---- the connection of a client

    pub fn connect(self: &Arc<Self>, person: &str, client: &str) -> (Connected, mpsc::Receiver<Push>) {
        let (tx, rx) = mpsc::channel(512);
        let number = self.streams_opened.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let key = (person.to_string(), client.to_string());
        self.streams.lock().unwrap().insert(key.clone(), (number, tx));
        let back = self.with(|s| {
            let now = Instant::now();
            let back = s.connected(person, client, true, now);
            back.into_iter().map(|id| (s.is_back(&id, now), id)).collect::<Vec<_>>()
        });
        for (what, id) in back {
            self.go_on(&id, what)
        }
        (Connected { hive: self.clone(), key, number }, rx)
    }

    /// A sign of life. Whoever was away gets the search that did not happen in the meantime.
    pub fn here(self: &Arc<Self>, me: &str) {
        let now = Instant::now();
        let what = self.with(|s| if s.here(me, now) { s.is_back(me, now) } else { Return::default() });
        self.go_on(me, what)
    }

    /// An agent took a step, or finished. Nobody was brought to it while it rested, so what is still open is looked for again.
    pub fn moved(self: &Arc<Self>, me: &str, steps: u64, idle: bool, read: &[u64]) {
        let what = self.with(|s| {
            let now = Instant::now();
            let away = !s.is_around(me, now);
            s.progress(me, steps, idle, read, now);
            // Also if the news of its first steps was lost.
            if away && s.is_around(me, now) { s.goes_on_again(me, now) } else { Return::default() }
        });
        self.go_on(me, what)
    }

    fn go_on(self: &Arc<Self>, me: &str, what: Return) {
        if let Some((keys, since)) = what.news {
            self.search(me, keys, Against::New(since))
        }
        self.start(me, what.open)
    }

    // ---- searching

    /// What the knowledge base has about each of these problems. Without one, or if it is away, that is nothing.
    async fn known(&self, me: &str, keys: &[String]) -> Vec<(String, Vec<u64>)> {
        let Some(asker) = self.knowledge.settings().and_then(|k| Some((k, self.with(|s| s.asker(me, keys))?))) else { return vec![] };
        let (settings, asker) = asker;
        let names: Vec<_> = self.people.read().unwrap().teams().iter().filter_map(|t| Some((t.name.clone(), settings.team(&t.name)?))).collect();
        let ask = asker.troubles.iter().map(|t| async {
            let found = self.knowledge.search(&asker.team, &t.text).await.unwrap_or_else(|fault| {
                if matches!(fault, Fault::Away(_)) {
                    self.with(|s| s.missed(me, &t.key))
                }
                vec![]
            });
            (t.key.clone(), self.with(|s| s.learn(&asker.team, s.of_others(me, found), &names)))
        });
        futures::future::join_all(ask).await
    }

    /// What Hive remembers may have been removed or corrected in the knowledge base since. If it does not answer, Hive goes by what it knows.
    async fn check_memory(&self, found: &Hits) {
        let kept = self.with(|s| s.kept_there(found));
        futures::future::join_all(kept.into_iter().map(|(id, team, k)| async move {
            if let Ok(now) = self.knowledge.standing(&team, k.entry).await {
                self.with(|s| s.still_there(id, now.filter(|n| n.0 == k.wording).map(|n| n.1)))
            }
        }))
        .await;
    }

    /// Problems that came up while the knowledge base was away: it is asked now.
    pub async fn catch_up(self: Arc<Self>) {
        if self.knowledge.is_ready() {
            let missed = self.with(|s| {
                let missed = s.take_missed(Instant::now());
                missed.iter().for_each(|m| s.search_started(&m.0));
                missed
            });
            futures::future::join_all(
                missed.into_iter().map(|(me, keys)| self.clone().look(me.clone(), keys, Against::KnowledgeBase, Running(self.clone(), me))),
            )
            .await;
        }
    }

    /// Whether a new question is about something that the agent has open already. Without an answer it stands for itself.
    async fn relate(&self, me: &str, keys: &[String]) {
        for key in keys {
            let Some((question, open)) = self.with(|s| s.may_be_about(me, key)) else { continue };
            let texts: Vec<String> = open.iter().map(|o| o.1.clone()).collect();
            if let Ok(Some(i)) = self.search.same_problem(&question, &texts).await {
                self.with(|s| s.is_about(me, key, &open[i].0, Instant::now()))
            }
        }
    }

    /// A failing check or a question: against everybody. First a quick look, a few profiles per question. Then a thorough one, only for what is still unexplained.
    async fn look(self: Arc<Self>, me: String, keys: Vec<String>, against: Against, run: Running) {
        let _run = run;
        let known = self.known(&me, &keys).await;
        let ids: Vec<u64> = known.iter().flat_map(|k| k.1.clone()).collect();
        let mut hints: HashMap<String, Vec<Hit>> = HashMap::new();
        for (size, look) in [(QUICK, Look::Quick), (THOROUGH, Look::Thorough)] {
            let news = matches!(against, Against::New(_));
            if news && look == Look::Thorough {
                break;
            }
            let left: Vec<String> = self.with(|s| keys.iter().filter(|k| news || !s.has_help(&me, k)).cloned().collect());
            let (asker, cards) = self.with(|s| {
                let cards = match against {
                    Against::Everybody => [s.cards(&me, &ids), s.known_cards(&ids)].concat(),
                    Against::KnowledgeBase => s.known_cards(&ids),
                    Against::New(since) => s.new_cards(&me, &left, &ids, since),
                };
                (s.asker(&me, &left), cards)
            });
            let Some(asker) = asker else { return };
            if cards.is_empty() {
                break;
            }
            let cards = likely_first(&asker, cards);
            let (likely, rest) = cards.split_at(if look == Look::Quick { LIKELY.min(cards.len()) } else { cards.len() });
            let turn = if look == Look::Quick { Turn::Likely } else { Turn::Later };
            // At the same time, so that nobody waits longer for it.
            let related = async {
                if look == Look::Quick {
                    self.relate(&me, &left).await
                }
            }
            .shared();
            let (first, others) = futures::join!(
                self.part(&me, &asker, likely, size, look, turn, related.clone()),
                self.part(&me, &asker, rest, size, look, Turn::Rest, related)
            );
            if first.is_none() && others.is_none() {
                return self.with(|s| {
                    for (key, ids) in &known {
                        let possible = s.unjudged(ids);
                        s.hint(&me, key, &possible, Instant::now())
                    }
                    s.settle_in(&me, &keys);
                    if let Against::New(since) = against {
                        s.still_to_search(&me, since)
                    }
                    s.no_search(&me)
                });
            }
            for (key, maybe) in first.into_iter().chain(others).flatten() {
                hints.entry(key).or_default().extend(maybe)
            }
        }
        self.with(|s| {
            for (key, maybe) in &hints {
                if !maybe.is_empty() {
                    s.hint(&me, key, maybe, Instant::now())
                }
            }
            s.settle_in(&me, &keys);
            if matches!(against, Against::Everybody) {
                s.nobody(&me, &keys)
            }
        });
    }

    /// Some of the cards: whoever clearly fits is brought in at once. Returns the hints, or nothing if the model did not answer at all.
    #[allow(clippy::too_many_arguments)]
    async fn part(
        &self,
        me: &str,
        asker: &Asker,
        cards: &[Card],
        size: usize,
        look: Look,
        turn: Turn,
        related: impl Future<Output = ()>,
    ) -> Option<Vec<(String, Vec<Hit>)>> {
        if cards.is_empty() {
            return None;
        }
        // Dealt out like playing cards, so that one question does not get all the long profiles.
        let parts = cards.len().div_ceil(size);
        let groups: Vec<Vec<_>> = (0..parts).map(|i| cards.iter().skip(i).step_by(parts).cloned().collect()).collect();
        let search = futures::future::join_all(groups.iter().map(|g| self.search.fits(std::slice::from_ref(asker), g, look, turn)));
        let (answers, ()) = futures::join!(search, related);
        if answers.iter().all(Result::is_err) {
            return None;
        }
        let mut found = Hits::new();
        for (key, hits) in answers.into_iter().flatten().flatten() {
            found.entry(key).or_default().extend(hits)
        }
        let found = self.search.judge(asker, cards, found).await;
        self.check_memory(&found).await;
        let mut hints = vec![];
        self.with(|s| {
            for ((_, key), hits) in found {
                let (sure, maybe): (Vec<_>, Vec<_>) = hits.into_iter().partition(|h| s.is_sure(h));
                if !sure.is_empty() {
                    s.gather(me, &key, &sure, Instant::now())
                }
                hints.push((key, maybe))
            }
        });
        Some(hints)
    }

    fn start(self: &Arc<Self>, me: &str, keys: Vec<String>) {
        if keys.is_empty() {
            return;
        }
        self.search(me, keys, Against::Everybody)
    }

    fn search(self: &Arc<Self>, me: &str, keys: Vec<String>, against: Against) {
        self.with(|s| s.search_started(me));
        tokio::spawn(self.clone().look(me.into(), keys, against, Running(self.clone(), me.into())));
    }

    /// Something new was learned: somebody may have been waiting for exactly this. One waiting agent per question, because short questions are quick and miss less.
    async fn announce(self: Arc<Self>, me: String, wait: Duration) {
        tokio::time::sleep(wait).await;
        if let Some((mine, others)) = self.with(|s| s.take_work(&me)) {
            let (hive, me) = (self.clone(), me.clone());
            tokio::spawn(async move {
                if let Ok(same) = hive.search.same_work(&mine, &others).await {
                    hive.with(|s| s.share(&me, &same, Instant::now()))
                }
            });
        }
        let (card, waiting) = self.with(|s| {
            let added = s.take_news(&me);
            if added.is_empty() {
                return (None, vec![]);
            }
            let waiting = s.waiting_for(&me, Instant::now());
            for w in &waiting {
                s.search_started(&w.id)
            }
            (s.card(&me, Some(&added)), waiting)
        });
        let runs: Vec<_> = waiting.iter().map(|w| Running(self.clone(), w.id.clone())).collect();
        let Some(card) = card else { return };
        futures::future::join_all(waiting.into_iter().zip(runs).map(|(w, _run)| {
            let (hive, cards) = (self.clone(), std::slice::from_ref(&card));
            async move {
                let _run = _run;
                let Ok(found) = hive.search.fits(std::slice::from_ref(&w), cards, Look::Quick, Turn::Later).await else { return };
                let found = hive.search.judge(&w, cards, found).await;
                hive.with(|s| {
                    for ((_, key), hits) in found {
                        let (sure, maybe): (Vec<_>, Vec<_>) = hits.into_iter().partition(|h| h.sure);
                        if !sure.is_empty() {
                            s.gather(&w.id, &key, &sure, Instant::now())
                        } else if !maybe.is_empty() {
                            s.hint(&w.id, &key, &maybe, Instant::now())
                        }
                    }
                });
            }
        }))
        .await;
    }

    pub fn failed(self: &Arc<Self>, me: &str, checks: &[Trouble]) {
        let checks: Vec<_> = checks.iter().map(|t| (t.key.clone(), t.text.clone())).collect();
        let fresh = self.with(|s| s.failed(me, &checks, Instant::now()));
        self.start(me, fresh);
    }

    // ---- into the knowledge base

    pub fn connect_knowledge(self: &Arc<Self>, settings: Option<Knowledge>) {
        let address = settings.as_ref().map(|k| k.address().to_string());
        self.knowledge.set(settings);
        if let Some(a) = address {
            self.with(|s| s.connected_to(&a))
        }
        self.keep_soon()
    }

    fn keep_soon(self: &Arc<Self>) {
        if self.knowledge.is_set() {
            tokio::spawn(self.clone().keep());
        }
    }

    /// Saves what was settled and is not there yet, and objects to what was removed here. Whatever does not work now stays for the next time.
    pub async fn keep(self: Arc<Self>) {
        let (Ok(_alone), Some(settings), true) = (self.keeping.try_lock(), self.knowledge.settings(), self.knowledge.is_ready()) else { return };
        self.knowledge.forget_problems_except(&self.people.read().unwrap().teams().iter().filter_map(|t| settings.team(&t.name)).collect());
        // Teams it does not know, and answers it did not take: the others should not wait for them.
        let (mut teams, mut tried) = (BTreeSet::new(), BTreeSet::new());
        for o in self.with(|s| s.take_objections()) {
            let proof = Proof { link: o.link.clone(), quote: Some("Somebody removed this answer in Hive because it is wrong.".into()) };
            // Refused: somebody has changed or removed the entry since. Then it is not this answer any more.
            if let Err(Fault::Away(_) | Fault::Denied(_)) = self.knowledge.prove(&o.team, o.entry, &o.wording, &proof, false).await {
                self.with(|s| s.object(o))
            }
        }
        while let Some(next) = self.with(|s| s.to_keep(&|team, id| !teams.contains(team) && !tried.contains(&id), Instant::now())) {
            tried.insert(next.id);
            match self.save(&settings, &next).await {
                Ok(kept) => self.with(|s| s.kept(next.id, kept)),
                Err(Fault::Refused(status, why)) => {
                    tracing::warn!(status, why, "the knowledge base did not take an answer");
                    self.with(|s| s.not_kept(next.id, status, Instant::now()))
                }
                Err(Fault::Denied(_)) => {
                    teams.insert(next.team);
                }
                Err(Fault::Away(_)) => return,
            }
        }
    }

    /// Without a verdict it counts as new. Rather twice than lost.
    async fn compare(&self, a: &ToKeep, known: &[Entry]) -> Verdict {
        if known.is_empty() {
            return Verdict::New;
        }
        let texts: Vec<String> = known.iter().map(|k| k.text.clone()).collect();
        self.search.compare(&a.text, &texts).await.unwrap_or(Verdict::New)
    }

    /// Under which number the answer is there afterwards: as a new entry, or as one that says the same already.
    async fn save(&self, settings: &Knowledge, a: &ToKeep) -> Result<Kept, Fault> {
        let visible_to = a.readers.as_ref().map(|r| r.iter().filter_map(|t| settings.team(t)).collect::<Vec<_>>());
        let everybody = visible_to.is_none();
        let mut new =
            NewEntry { about: a.topic.clone(), text: a.text.clone(), proof: Proof { link: a.link.clone(), quote: None }, visible_to, overrides: vec![] };
        // Something that not every reader of the answer may read does not stand for it.
        let seen_by_all =
            |k: &Entry| k.limited.as_ref().is_none_or(|v| new.visible_to.as_ref().is_some_and(|readers| readers.iter().all(|r| v.contains(r) || k.team == *r)));
        let known: Vec<_> = self.knowledge.search(&a.team, &a.text).await?.into_iter().filter(seen_by_all).collect();
        // The same words, from an earlier time or a try that got through after all: it recognizes them itself.
        let (repeated, mut others): (Vec<_>, Vec<_>) = known.into_iter().partition(|k| k.text == a.text);
        let doubted = repeated.iter().any(|k| k.doubtful);
        let mut verdict = if repeated.is_empty() || doubted { self.compare(a, &others).await } else { Verdict::New };
        let mut same = None;
        if let Verdict::Same(i) = verdict {
            let there = others.remove(i);
            // It was in doubt and is right after all. Then what spoke against it is wrong.
            verdict = if there.doubtful { self.compare(a, &others).await } else { Verdict::New };
            same = repeated.is_empty().then_some(there)
        }
        // An objection that not everybody can read would leave the others puzzled.
        let wrong: Vec<&Entry> = if let (Verdict::Contradicts(all), true) = (verdict, everybody) { all.iter().map(|i| &others[*i]).collect() } else { vec![] };
        new.overrides = wrong.iter().map(|k| k.id).collect();
        // Repeating what one was shown is no second opinion.
        if let (Some(k), true) = (repeated.iter().find(|k| a.shown.contains(&k.id)), wrong.is_empty()) {
            return Ok(Kept { entry: k.id, wording: k.wording.clone(), written: false });
        }
        if let Some(there) = same {
            // If it was not the same after all, its own words are at least in the proof.
            let words = a.text.split_once("Settled: ").map_or(a.text.as_str(), |t| t.1);
            let proof = Proof { quote: everybody.then(|| words.chars().take(QUOTE).collect()), ..new.proof.clone() };
            for k in wrong {
                match self.knowledge.prove(&a.team, k.id, &k.wording, &proof, false).await {
                    Err(Fault::Refused(..)) => {}
                    done => done?,
                }
            }
            let kept = Kept { entry: there.id, wording: there.wording, written: false };
            if a.shown.contains(&kept.entry) {
                return Ok(kept);
            }
            match self.knowledge.prove(&a.team, kept.entry, &kept.wording, &proof, true).await {
                Err(Fault::Refused(..)) => {}
                done => return done.map(|()| kept),
            }
        }
        let saved = match self.knowledge.save(&a.team, &new).await {
            // It does not know one of the teams, or the other entry is gone: then the plain answer, for the own team only if it is not for everybody.
            Err(Fault::Refused(400..=499, _)) if !new.overrides.is_empty() || new.visible_to.as_ref().is_some_and(|v| !v.is_empty()) => {
                (new.overrides, new.visible_to) = (vec![], new.visible_to.map(|_| vec![]));
                self.knowledge.save(&a.team, &new).await
            }
            done => done,
        };
        saved.map(|(entry, wording)| Kept { entry, wording, written: true })
    }

    pub fn remove_answer(self: &Arc<Self>, id: u64, team: Option<&str>) -> bool {
        let done = self.with(|s| s.remove_answer(id, team));
        self.keep_soon();
        done
    }

    // ---- the tools of an agent

    pub fn tool(self: &Arc<Self>, me: &str, tool: &str, input: &Value) -> String {
        let text = |k: &str| input[k].as_str().unwrap_or_default().to_string();
        let now = Instant::now();
        let done = match tool {
            "hive_profile" => {
                let learned: Vec<String> = match &input["learned"] {
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(Into::into)).collect(),
                    v => v.as_str().map(|s| s.lines().map(Into::into).collect()).unwrap_or_default(),
                };
                let saved = self.with(|s| {
                    s.profile(me, &text("working_on"), &learned)
                        .map(|(added, lost)| (if added.is_empty() && !s.has_new_work(me) { None } else { s.news(me, added, now) }, lost))
                });
                saved.map(|(when, lost)| {
                    if let Some(wait) = when {
                        tokio::spawn(self.clone().announce(me.into(), wait));
                    }
                    format!("SAVED.{lost}")
                })
            }
            "hive_ask" => self.with(|s| s.ask(me, &text("text"), now)).map(|key| {
                self.start(me, vec![key]);
                "SENT. Whoever may know is brought into a room with you. Keep working, answers arrive on their own.".into()
            }),
            "hive_say" => self.with(|s| s.say(me, &text("room"), &text("text"), now)),
            "hive_solved" => {
                let (room, answer) = (text("room"), text("answer"));
                // Only the helper of a finished agent says that, for what is in its report.
                let done = self.with(|s| if input["report"] == true { s.reported(me, &room, &answer, now) } else { s.solved(me, &room, &answer, now) });
                self.keep_soon();
                done
            }
            _ => Err(format!("There is no such tool. Tools: {}.", TOOLS.join(", "))),
        };
        done.unwrap_or_else(|e| e)
    }

    /// Before an agent finishes: is help still on the way? Returns as soon as there is something to read or nothing left to wait for.
    pub async fn last_look(&self, me: &str, at_most: Duration) -> (Vec<Message>, Duration) {
        let started = Instant::now();
        let until = started + at_most.min(self.last_look);
        let _looking = Looking::new(self, me);
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let done = {
                let s = self.swarm.lock().unwrap();
                s.has_news(me) || !s.worth_waiting(me)
            };
            if done || Instant::now() >= until {
                let news = self.with(|s| {
                    s.remind(me, s.has_news(me));
                    s.unread(me)
                });
                return (news, started.elapsed());
            }
            let _ = tokio::time::timeout_at(until.into(), changed).await;
        }
    }

    /// The token was replaced: open connections with the old one end.
    pub fn disconnect(&self, person: &str) {
        self.streams.lock().unwrap().retain(|(p, _), _| p != person)
    }

    pub fn rights_changed(&self) {
        self.with(|s| s.rights_changed(Instant::now()))
    }
}

/// Ends when the client goes away.
pub struct Connected {
    hive: Arc<Hive>,
    key: (String, String),
    number: u64,
}
impl Drop for Connected {
    fn drop(&mut self) {
        let mut streams = self.hive.streams.lock().unwrap();
        // Only if no newer connection of the same client has taken over.
        if streams.get(&self.key).is_none_or(|(n, _)| *n == self.number) {
            streams.remove(&self.key);
            drop(streams);
            self.hive.with(|s| s.connected(&self.key.0, &self.key.1, false, Instant::now()));
        }
    }
}
