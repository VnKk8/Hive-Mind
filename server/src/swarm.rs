//! Agents, rooms and what they found out. Only rules and state: no network, no model, no waiting.
use crate::{
    knowledge::Entry,
    people::People,
    search::{Asker, Card, Hit, Hits, Kind, Trouble, team},
    text::{clean, lines},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    sync::{Arc, RwLock},
    time::{Duration, Instant, SystemTime},
};

pub const TEXT: usize = 600;
/// Characters of the name of a check.
const NAME: usize = 200;
const LEARNED: usize = 10;
/// One fact fits easily. Several facts in one line are hard to find and hard to quote.
const LINE: usize = 400;
const OPEN_TROUBLES: usize = 10;
const POSTS_PER_HOUR: usize = 30;
const REMEMBERED: usize = 200;
/// Entries of the knowledge base that were found lately.
const FOUND: usize = 500;
/// Nobody has judged whether they fit, so only the best ones.
const UNJUDGED: usize = 3;
/// The longest text that the knowledge base takes, and the longest that is shown of an answer.
const WHOLE: usize = 900;
/// How often an answer is offered that it does not take.
const TRIES: u8 = 3;
const OWN: &str = "only for your team, do not pass it on";
const PER_CARD: usize = 10;
const LAST_POSTS: usize = 6;
const LAST_LINES: usize = 8;
const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(24 * 3600);
const CASES: usize = 5000;
const QUIET_ROOM: Duration = Duration::from_secs(2 * 3600);
/// So long after an agent has finished, it still counts as there: its helper answers for it, and help still reaches it. Then its rooms close.
pub const STAYS: Duration = Duration::from_secs(10 * 60);
const OLD_TROUBLE: Duration = Duration::from_secs(8 * 3600);
const SEARCH_AGAIN: Duration = Duration::from_secs(10 * 60);
/// The names that a text has in it as words of their own: "fee" is not in "coffee", and in "the express fee" it is not meant if there is a check "express fee".
fn spoken_of<'a>(text: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut text = text.to_lowercase();
    let mut names: Vec<(String, &str)> = names.map(|n| (n.to_lowercase(), n)).filter(|n| !n.0.is_empty()).collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.0.len()));
    let apart = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let mut found: Vec<String> = vec![];
    let mut last = String::new();
    for (small, name) in names {
        // The same name once more, or the same in other letters.
        if small == last {
            found.push(name.into());
            continue;
        }
        if text.match_indices(&small).any(|(i, _)| apart(text[..i].chars().next_back()) && apart(text[i + small.len()..].chars().next())) {
            text = text.replace(&small, "\0");
            found.push(name.into());
            last = small
        }
    }
    found
}

/// Whoever has waited for its person this long is resting: nobody brings it into a room, and Live does not show it.
const LONG_IDLE: Duration = Duration::from_secs(30 * 60);
/// A program whose connection broke is away after this time, one that never holds a connection after the longer one.
const LOST: Duration = Duration::from_secs(90);
pub const SILENT: Duration = Duration::from_secs(30 * 60);
const SESSIONS: usize = 50;
const INBOX: usize = 50;
const SEARCHES_PER_HOUR: usize = 60;
/// New lines of a profile are compared at once this many times a minute, then they are collected.
const NEWS_PER_MINUTE: usize = 6;
const MINUTE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub working_on: String,
    pub learned: Vec<String>,
}

#[derive(Debug, Clone)]
struct Open {
    key: String,
    name: String,
    text: String,
    question: bool,
    solved: bool,
    /// Hive keeps what the report of its agent said about it at this step. It stays open, because a colleague may still know better.
    kept: Option<u64>,
    since: Instant,
    /// Its agent knows that nobody was found.
    nobody: bool,
    /// Everything of one agent with the same topic is one problem and belongs in one room. It is the key of the first one,
    /// or the room of a colleague that a question is about.
    topic: String,
}

impl Open {
    fn full(&self) -> String {
        if self.question { self.text.clone() } else { format!("{}: {}", self.name, self.text) }
    }
    fn title(&self) -> String {
        if self.question { format!("your question \"{}\"", self.text) } else { format!("your failing check \"{}\"", self.name) }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Message {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    pub text: String,
    /// Changes no answer, so it wakes nobody who is done.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub note: bool,
    /// About a problem of the reader. Everything else in a room is about somebody else's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    #[serde(skip)]
    from: BTreeSet<String>,
}

/// What goes out to a client at once. The message also stays with the session until the client says that the agent has read it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Push {
    Message {
        session: String,
        #[serde(flatten)]
        message: Message,
    },
    Drop {
        session: String,
        ids: Vec<u64>,
    },
    Gone {
        /// The person was removed or changed teams: nothing of the old profile and problems may come along.
        session: String,
    },
}

#[derive(Debug)]
pub struct Session {
    pub person: String,
    pub team: String,
    pub project: String,
    pub client: String,
    pub kind: String,
    /// False when the program was closed or its connection is gone. The profile can still help for a while.
    pub online: bool,
    /// Closed for good. Without it the session is only away, and comes back with everything it had.
    ended: bool,
    /// Has held a connection for messages at least once.
    streamed: bool,
    /// Since when it has finished its work and waits for its person. Never woken.
    idle: Option<Instant>,
    /// Its program can answer from what the agent knows without touching its session: the questions of others never reach the agent itself.
    quiet: bool,
    steps: u64,
    profile: Option<Profile>,
    troubles: Vec<Open>,
    rooms: HashMap<String, String>,
    inbox: Vec<Message>,
    /// The last messages that were taken back. Its program may have been out of reach then.
    dropped: VecDeque<u64>,
    /// Searches still running for it.
    pub searching: u32,
    /// Last looks it is waiting in. Meanwhile it says nothing.
    looking: u32,
    /// Since when it is not around, so that nobody has looked for it.
    paused: Option<Since>,
    posts: VecDeque<Instant>,
    searches: VecDeque<Instant>,
    news: VecDeque<Instant>,
    /// Lines that wait to be compared together.
    added: Vec<String>,
    /// Has started on something else since anybody looked who does the same.
    new_work: bool,
    /// When it last wrote down something new.
    learned_at: Instant,
    keys: u32,
    /// The entries of the knowledge base that its answers have become: it is no second opinion on itself. And whether they are the words of its report.
    saved: HashMap<u64, bool>,
    contact: Instant,
    lost: Option<Instant>,
    /// Knows already that the search does not work, or that it has used up its searches.
    told: bool,
    limited: bool,
}

impl Session {
    fn resting(&self, now: Instant) -> bool {
        self.idle.is_some_and(|since| now.duration_since(since) > LONG_IDLE)
    }

    /// Still at work, or finished only a few minutes ago.
    fn around(&self, now: Instant) -> bool {
        !self.idle.is_some_and(|since| now.duration_since(since) > STAYS) && (self.online || now.saturating_duration_since(self.last()) <= STAYS)
    }

    /// Has to be called before a sign of life changes what tells it.
    fn note_pause(&mut self, now: Instant) {
        if !self.around(now) || !self.online {
            let seen = if self.online { now } else { self.last() };
            let left = self.idle.map_or(seen, |t| seen.min(t + STAYS));
            self.paused.get_or_insert((left, SystemTime::now() - (now - left)));
        }
    }

    /// Somebody who asks it something now can expect an answer.
    fn could_answer(&self, now: Instant) -> bool {
        self.online && if self.quiet { self.around(now) } else { self.idle.is_none() }
    }

    /// For how many more minutes it answers its colleagues, although it has finished.
    fn helps(&self, now: Instant) -> Option<u64> {
        let since = self.idle.filter(|_| self.quiet && self.could_answer(now))?;
        Some((STAYS - now.saturating_duration_since(since)).as_secs().div_ceil(60).max(1))
    }

    /// The last sign of life.
    fn last(&self) -> Instant {
        self.lost.map_or(self.contact, |t| t.max(self.contact))
    }
}

/// What an agent has said here. What it settled or asked is about its own case.
fn words_of<'a>(room: &'a Room, id: &'a str) -> impl Iterator<Item = &'a Post> {
    room.posts.iter().filter(move |p| p.from == id && !p.settled && !p.question)
}

/// It has said something about its line. Whoever has only asked back has not.
fn has_told(room: &Room, id: &str) -> bool {
    words_of(room, id).any(|p| !only_asks(&p.text))
}

/// What a room is about, in a few words.
fn subject(room: &Room) -> String {
    room.check.clone().unwrap_or_else(|| room.text.chars().take(100).collect())
}

/// How a sentence ends with this word. The question mark inside a link does not end one.
fn end(word: &str) -> Option<char> {
    word.trim_end_matches(|c: char| !c.is_alphanumeric() && !ENDS.contains(&c)).chars().last().filter(|c| ENDS.contains(c))
}
const ENDS: [char; 5] = ['.', '!', '?', '\u{ff1f}', '\u{3002}'];

/// Something in it is a question.
fn asks(text: &str) -> bool {
    text.contains('\u{ff1f}') || text.split_whitespace().any(|w| end(w) == Some('?'))
}

/// Nothing in it but a question, and perhaps a word or two like "Sure."
fn only_asks(text: &str) -> bool {
    let mut words = 0;
    for w in text.split_whitespace() {
        words += 1;
        match end(w) {
            Some('?' | '\u{ff1f}') => words = 0,
            Some(_) if words > 3 => return false,
            Some(_) => words = 0,
            None => {}
        }
    }
    asks(text) && words <= 3
}

/// Drops what is older than `within` and says whether there is room for one more.
fn has_place(times: &mut VecDeque<Instant>, within: Duration, most: usize, now: Instant) -> bool {
    while times.front().is_some_and(|t| now.duration_since(*t) > within) {
        times.pop_front();
    }
    times.len() < most
}

#[derive(Debug, Clone)]
struct Line {
    from: Source,
    text: String,
    sure: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Session(String),
    Memory(u64),
    Known(u64),
}

#[derive(Debug, Clone)]
struct Post {
    from: String,
    /// With its line breaks, because only people read it here.
    text: String,
    /// What the agent really said, if not everybody may read that. It is shown nowhere.
    said: String,
    at: SystemTime,
    settled: bool,
    question: bool,
    /// Said for the agent after it had finished, so its person has not seen it.
    after: bool,
    /// Said in another room, and about this problem there.
    about: Option<String>,
    /// Only these have heard it, because the room rested or it was said in another one.
    only: Option<Vec<String>>,
    /// As which answer Hive keeps it.
    answer: Option<u64>,
}

/// What somebody says in a room.
#[derive(Clone, Copy, PartialEq)]
enum Say {
    Words,
    /// With hive_ask, also without a question mark.
    Question,
    Settled,
}

/// The same moment on both clocks.
pub type Since = (Instant, SystemTime);

/// What to look for when an agent goes on after a rest.
#[derive(Debug, Default)]
pub struct Return {
    /// Problems without help: against everybody.
    pub open: Vec<String>,
    /// Problems whose rooms go on: only against what has come since.
    pub news: Option<(Vec<String>, Since)>,
}

#[derive(Debug)]
struct Room {
    id: String,
    text: String,
    members: Vec<String>,
    /// Members whose own problem this is.
    askers: Vec<String>,
    lines: Vec<Line>,
    posts: Vec<Post>,
    /// Only possible links, which nobody but the asker has seen. Whoever wrote them comes in when the asker says something.
    maybe: Vec<Line>,
    /// Steps of a member when it had read what it was asked here.
    read_at: HashMap<String, u64>,
    /// Who has spoken since the last question.
    answered: BTreeSet<String>,
    /// Their line is on the table here, and they were asked about it in another room already. What they say about it there counts here too.
    /// They come in as soon as an asker says something.
    on_call: BTreeSet<String>,
    /// Every team whose words everybody in the room can read. Only somebody who may meet all of them comes in.
    teams: BTreeSet<String>,
    opened: SystemTime,
    active: Instant,
    closed: bool,
    /// Closed, but a problem here is still open: everybody who needs it has paused, or nobody has spoken for long. It keeps the
    /// problem and goes on when somebody needs it again. These were asked something here and had not read it yet.
    rest: Option<BTreeSet<String>>,
    solved: bool,
    /// These askers were reminded to say what the answer was.
    reminded: BTreeSet<String>,
    /// Something was shown here that not everybody may read, so the answer stays in the team.
    own: bool,
    /// Nobody has a problem here: the members work on the same thing.
    work: bool,
    /// Where the problem came up, and the name of the check. No name: it is a question.
    project: String,
    check: Option<String>,
    /// Turned out to be about the same as this older room.
    merged: Option<String>,
}

/// The answer that is being saved right now. It may be replaced meanwhile.
struct Saving {
    id: u64,
    by: String,
    report: bool,
    /// If somebody has removed it: whose it was and where it was said.
    removed: Option<(String, String)>,
}

#[derive(Debug, Clone)]
struct Answer {
    id: u64,
    /// The agent that has said it, and whether that was only in its report. Then its problem is still open, and its own words do not explain it.
    by: String,
    report: bool,
    problems: Vec<String>,
    team: String,
    about: String,
    text: String,
    teams: BTreeSet<String>,
    /// For people: the same without the words around it, and with its line breaks.
    answer: String,
    rests_on: Vec<String>,
    project: String,
    at: SystemTime,
    /// How many problems it has explained since.
    used: u32,
    /// Rests on something that not everybody may read, so it stays in the team.
    own: bool,
    /// How it is called and what it says in the knowledge base, and where it was said.
    topic: String,
    written: String,
    link: String,
    keep: Keep,
    /// The entries of the knowledge base that were shown in the room. Whoever repeats one does not confirm it.
    shown: Vec<u64>,
    /// How often it was tried to save it, and when it may be tried again.
    tried: u32,
    not_before: Option<Instant>,
    /// Somebody has objected to it in the knowledge base.
    doubted: bool,
}

/// Whether an answer is in the knowledge base.
#[derive(Debug, Clone, PartialEq)]
enum Keep {
    /// Not yet. It has refused it this many times.
    Waiting(u8),
    Done(Kept),
    /// It does not take it.
    Refused,
    /// It was never meant to last.
    Never,
}

/// As which entry an answer is in the knowledge base, and in which version.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub entry: u64,
    pub wording: String,
    /// In its own words. Otherwise another entry says the same.
    pub written: bool,
}

/// An answer on its way into the knowledge base.
#[derive(Debug, Clone)]
pub struct ToKeep {
    pub id: u64,
    pub team: String,
    pub topic: String,
    pub text: String,
    pub link: String,
    /// The other teams that may read it. None: everybody.
    pub readers: Option<Vec<String>>,
    pub shown: Vec<u64>,
}

/// An answer that was removed here although the knowledge base has it.
#[derive(Debug, Clone)]
pub struct Objection {
    pub team: String,
    pub entry: u64,
    pub wording: String,
    pub link: String,
}

/// A text with the answer in full. If it gets too long, the description of the problem is shortened, and then what the answer rests on.
fn told(head: &str, about: &str, answer: &str, rests: &str) -> String {
    let settled = format!("Settled: {answer}");
    let left = WHOLE.saturating_sub(head.chars().count() + settled.chars().count() + 4);
    let about: String = about.chars().take(left).collect();
    let end = if about.ends_with(['.', '?', '!']) { " " } else { ". " };
    format!("{head}: {about}{end}{settled}{rests}").chars().take(WHOLE).collect::<String>().trim_end().into()
}

/// Something that the knowledge base has shown.
#[derive(Debug)]
struct Known {
    entry: Entry,
    /// What its team is called here, if it is one of ours.
    by: Option<String>,
    /// The teams that have found it. The knowledge base decides who may, so a limited one is shown to nobody else.
    teams: BTreeSet<String>,
}

/// What became of a problem. For the dashboard, so it holds no words.
#[derive(Debug)]
struct Case {
    session: String,
    key: String,
    team: String,
    question: bool,
    since: Instant,
    at: u64,
    /// When somebody was found, who, and whether it was an answer that Hive had kept.
    found: Option<Duration>,
    by: BTreeSet<String>,
    kept: bool,
    maybe: bool,
    nobody: bool,
    settled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub at: u64,
    pub what: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    pub teams: Vec<String>,
}

pub struct Swarm {
    people: Arc<RwLock<People>>,
    keep_profiles: Duration,
    sessions: BTreeMap<String, Session>,
    rooms: Vec<Room>,
    memory: VecDeque<Answer>,
    known: VecDeque<Known>,
    saving: Option<Saving>,
    objections: VecDeque<Objection>,
    /// The address of the knowledge base, to notice when it is another one.
    base: Option<String>,
    /// Problems that it was not asked about, because it was away.
    missed: BTreeMap<String, BTreeSet<String>>,
    counter: u64,
    out: Vec<(String, String, Push)>,
    events: VecDeque<Event>,
    cases: VecDeque<Case>,
    rooms_opened: u64,
}

pub fn unix(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Swarm {
    pub fn new(people: Arc<RwLock<People>>, keep_profiles: Duration) -> Self {
        Self {
            people,
            keep_profiles,
            sessions: BTreeMap::new(),
            rooms: vec![],
            memory: VecDeque::new(),
            known: VecDeque::new(),
            saving: None,
            objections: VecDeque::new(),
            base: None,
            missed: BTreeMap::new(),
            counter: 0,
            out: vec![],
            events: VecDeque::new(),
            cases: VecDeque::new(),
            rooms_opened: 0,
        }
    }

    fn next(&mut self) -> u64 {
        self.counter += 1;
        self.counter
    }
    fn may(&self, a: &str, b: &str) -> bool {
        self.people.read().unwrap().may_meet(a, b)
    }
    fn may_all<'a>(&self, who: &str, teams: impl IntoIterator<Item = &'a String>) -> bool {
        teams.into_iter().all(|t| self.may(who, t))
    }
    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.get(id)
    }
    fn at(&self, room: &str) -> Option<usize> {
        self.rooms.iter().position(|r| r.id == room)
    }
    fn room_of(&self, me: &str, key: &str) -> Option<usize> {
        self.sessions.get(me)?.rooms.get(key).and_then(|r| self.at(r))
    }
    pub fn has_room(&self, me: &str, key: &str) -> bool {
        self.room_of(me, key).is_some_and(|r| !self.rooms[r].closed)
    }
    fn note(&mut self, what: &'static str, room: Option<usize>, teams: Vec<String>) {
        let room = room.map(|r| self.rooms[r].id.clone());
        self.events.push_back(Event { at: unix(SystemTime::now()), what, room, teams });
        if self.events.len() > 100 {
            self.events.pop_front();
        }
    }

    // ---- what became of a problem

    /// A question about something that was open already is no case of its own.
    fn case(&mut self, session: &str, key: &str) -> Option<&mut Case> {
        let topic = self.trouble(session, key).map_or(key, |t| &t.topic).to_string();
        self.cases.iter_mut().rev().find(|c| c.session == session && c.key == topic)
    }

    fn open_case(&mut self, session: &str, key: &str, question: bool, now: Instant) {
        let Some(team) = self.sessions.get(session).map(|s| s.team.clone()) else { return };
        self.cases.push_back(Case {
            session: session.into(),
            key: key.into(),
            team,
            question,
            since: now,
            at: unix(SystemTime::now()),
            found: None,
            by: BTreeSet::new(),
            kept: false,
            maybe: false,
            nobody: false,
            settled: false,
        });
        if self.cases.len() > CASES {
            self.cases.pop_front();
        }
    }

    fn found(&mut self, session: &str, key: &str, by: &BTreeSet<String>, kept: bool, now: Instant) {
        if let Some(c) = self.case(session, key) {
            c.by.extend(by.iter().cloned());
            if c.found.is_none() {
                (c.found, c.kept) = (Some(now.duration_since(c.since)), kept)
            }
        }
    }

    /// Client and message, for everything said since the last call.
    pub fn outgoing(&mut self) -> Vec<(String, String, Push)> {
        std::mem::take(&mut self.out)
    }

    // ---- agents

    /// None if there is no such person (any more). The team is looked up here, so that nobody slips in with an old one.
    pub fn open(&mut self, person: &str, client: &str, project: &str, kind: &str, now: Instant) -> Option<String> {
        let team = self.people.read().unwrap().people().iter().find(|p| p.name == person)?.team.clone();
        let theirs = || self.sessions.iter().filter(|(_, s)| s.person == person);
        if theirs().count() >= SESSIONS
            && let Some(oldest) = theirs().min_by_key(|(_, s)| (s.online, s.last())).map(|(id, _)| id.clone())
        {
            self.forget(&oldest)
        }
        let id = format!("s{}", self.next());
        self.sessions.insert(
            id.clone(),
            Session {
                person: person.into(),
                team: team.clone(),
                project: {
                    let p = clean(project, 60);
                    if p.is_empty() { "a project".into() } else { p }
                },
                client: client.into(),
                kind: clean(kind, 20),
                online: true,
                ended: false,
                streamed: false,
                idle: None,
                quiet: false,
                steps: 0,
                profile: None,
                troubles: vec![],
                rooms: HashMap::new(),
                inbox: vec![],
                dropped: VecDeque::new(),
                searching: 0,
                posts: VecDeque::new(),
                searches: VecDeque::new(),
                news: VecDeque::new(),
                added: vec![],
                new_work: false,
                learned_at: now,
                looking: 0,
                paused: None,
                keys: 0,
                contact: now,
                lost: None,
                told: false,
                limited: false,
                saved: HashMap::new(),
            },
        );
        self.note("joined", None, vec![team]);
        Some(id)
    }

    /// The program was closed. What the agent wrote about itself can still help for a while, but nobody waits for it.
    pub fn close(&mut self, id: &str, now: Instant) {
        let Some(s) = self.sessions.get_mut(id) else { return };
        (s.online, s.ended, s.contact) = (false, true, now);
        s.troubles.clear();
        s.rooms.clear();
        s.inbox.clear();
        if s.profile.is_none() || self.keep_profiles.is_zero() {
            self.forget(id)
        }
        self.close_finished_rooms(now);
    }

    fn forget(&mut self, id: &str) {
        self.sessions.remove(id);
        for r in &mut self.rooms {
            r.members.retain(|m| m != id);
            r.askers.retain(|m| m != id);
            r.on_call.remove(id);
            r.maybe.retain(|l| l.from != Source::Session(id.into()))
        }
    }

    /// The connection for messages of a program begins or ends. Returns its sessions that were away and are back.
    pub fn connected(&mut self, person: &str, client: &str, yes: bool, now: Instant) -> Vec<String> {
        let mut back = vec![];
        for (id, s) in self.sessions.iter_mut().filter(|(_, s)| !s.ended && s.person == person && s.client == client) {
            if yes {
                s.note_pause(now);
                (s.lost, s.streamed) = (None, true);
                back.push(id.clone())
            } else {
                s.lost.get_or_insert(now);
            }
        }
        back.retain(|id| self.here(id, now));
        back
    }

    /// A sign of life. True if the session was away until now.
    pub fn here(&mut self, id: &str, now: Instant) -> bool {
        let Some(s) = self.sessions.get_mut(id).filter(|s| !s.ended) else { return false };
        s.note_pause(now);
        s.contact = now;
        !std::mem::replace(&mut s.online, true)
    }

    /// Exists, belongs to this person and was not closed.
    pub fn owns(&self, person: &str, id: &str) -> bool {
        self.sessions.get(id).is_some_and(|s| s.person == person && !s.ended)
    }

    /// More than a hint: somebody is there, or something is known that clearly fits.
    pub fn has_help(&self, me: &str, key: &str) -> bool {
        self.room_of(me, key).is_some_and(|r| !self.rooms[r].closed && (self.rooms[r].members.len() > 1 || !self.rooms[r].lines.is_empty()))
    }

    /// Open problems without a room. While an agent was away, nobody looked for it.
    fn alone(&self, id: &str) -> Vec<String> {
        let Some(s) = self.sessions.get(id) else { return vec![] };
        s.troubles.iter().filter(|t| !t.solved && !self.has_room(id, &t.key)).map(|t| t.key.clone()).collect()
    }

    fn without_help(&self, id: &str) -> Vec<String> {
        let Some(s) = self.sessions.get(id) else { return vec![] };
        s.troubles.iter().filter(|t| !t.solved && !self.has_help(id, &t.key)).map(|t| t.key.clone()).collect()
    }

    /// Its connection is back. If it has finished long ago, nothing starts before it goes on.
    pub fn is_back(&mut self, me: &str, now: Instant) -> Return {
        if self.sessions.get(me).is_none_or(|s| s.idle.is_some_and(|t| now.saturating_duration_since(t) > STAYS)) {
            return Return::default();
        }
        self.wake(me, now);
        self.left_to_search(me, self.alone(me))
    }

    /// It goes on after a pause. Nobody was brought to it meanwhile.
    pub fn goes_on_again(&mut self, me: &str, now: Instant) -> Return {
        self.wake(me, now);
        self.left_to_search(me, self.without_help(me))
    }

    fn left_to_search(&mut self, me: &str, open: Vec<String>) -> Return {
        let Some(s) = self.sessions.get_mut(me) else { return Return::default() };
        let since = s.paused.take();
        let others: Vec<String> = s.troubles.iter().filter(|t| !t.solved && !open.contains(&t.key)).map(|t| t.key.clone()).collect();
        Return { open, news: since.filter(|_| !others.is_empty()).map(|since| (others, since)) }
    }

    /// The search for what has come during its pause did not work. The next time it looks for that too.
    pub fn still_to_search(&mut self, me: &str, since: Since) {
        if let Some(s) = self.sessions.get_mut(me) {
            s.paused = Some(s.paused.map_or(since, |p| p.min(since)))
        }
    }

    /// Its rooms go on where they were.
    fn wake(&mut self, me: &str, now: Instant) {
        for r in 0..self.rooms.len() {
            if self.needs(me, &self.rooms[r]) {
                self.go_on_in(r, now)
            }
        }
        self.reach_out()
    }

    /// A room that rests opens again. Whoever had not read what it was asked is on call: `reach_out` asks it, unless it is asked elsewhere.
    fn go_on_in(&mut self, r: usize, now: Instant) {
        let Some(unread) = self.rooms[r].rest.take() else { return };
        (self.rooms[r].closed, self.rooms[r].active) = (false, now);
        self.note("room opened", Some(r), self.rooms[r].teams.iter().cloned().collect());
        for m in unread {
            if !has_told(&self.rooms[r], &m) {
                self.rooms[r].members.retain(|x| *x != m);
                self.rooms[r].on_call.insert(m);
            } else if self.rooms[r].members.contains(&m) {
                self.invite(&m, r)
            }
        }
    }

    /// Open, or it can be opened again.
    fn lives(&self, r: usize) -> bool {
        !self.rooms[r].closed || self.rooms[r].rest.is_some()
    }

    /// Whoever still needs this room.
    fn needing(&self, r: usize) -> Vec<String> {
        self.rooms[r].askers.iter().filter(|a| self.needs(a, &self.rooms[r])).cloned().collect()
    }

    /// Its program can answer for it without a step of the agent.
    pub fn answers_quietly(&mut self, id: &str) {
        if let Some(s) = self.sessions.get_mut(id) {
            s.quiet = true
        }
    }

    pub fn is_around(&self, id: &str, now: Instant) -> bool {
        self.sessions.get(id).is_some_and(|s| s.around(now))
    }

    pub fn could_answer(&self, id: &str, now: Instant) -> bool {
        self.sessions.get(id).is_some_and(|s| s.could_answer(now))
    }

    pub fn progress(&mut self, id: &str, steps: u64, idle: bool, read: &[u64], now: Instant) {
        let Some(s) = self.sessions.get_mut(id) else { return };
        s.note_pause(now);
        // Said again after a gap in the connection: that is not new. And what was overtaken on the way is over.
        if steps >= s.steps {
            s.idle = idle.then(|| s.idle.filter(|_| steps == s.steps).unwrap_or(now))
        }
        (s.steps, s.contact) = (s.steps.max(steps), now);
        let (done, left): (Vec<_>, Vec<_>) = std::mem::take(&mut s.inbox).into_iter().partition(|m| read.contains(&m.id));
        let more: BTreeSet<String> = left.iter().filter(|m| !m.note).filter_map(|m| m.room.clone()).collect();
        s.inbox = left;
        let at = s.steps;
        for room in done.into_iter().filter_map(|m| m.room).filter(|r| !more.contains(r)) {
            if let Some(r) = self.rooms.iter_mut().find(|r| r.id == room) {
                r.read_at.entry(id.into()).or_insert(at);
            }
        }
    }

    pub fn unread(&self, id: &str) -> Vec<Message> {
        self.sessions.get(id).map(|s| s.inbox.clone()).unwrap_or_default()
    }

    /// For a program whose connection is new: what is unread, and what is over.
    pub fn unread_of(&self, person: &str, client: &str) -> Vec<Push> {
        let mut all = vec![];
        for (id, s) in self.sessions.iter().filter(|(_, s)| s.person == person && s.client == client) {
            if !s.dropped.is_empty() {
                all.push(Push::Drop { session: id.clone(), ids: s.dropped.iter().copied().collect() })
            }
            all.extend(s.inbox.iter().map(|m| Push::Message { session: id.clone(), message: m.clone() }))
        }
        all
    }

    pub fn find(&self, person: &str, client: &str) -> Option<String> {
        self.sessions.iter().find(|(_, s)| !s.ended && s.person == person && s.client == client).map(|(id, _)| id.clone())
    }

    /// For programs that cannot count their own steps.
    pub fn stepped(&mut self, id: &str, now: Instant) {
        let n = self.sessions.get(id).map_or(0, |s| s.steps + 1);
        self.progress(id, n, false, &[], now)
    }

    pub fn read_all(&mut self, id: &str, now: Instant) -> Vec<Message> {
        let all = self.unread(id);
        let steps = self.sessions.get(id).map_or(0, |s| s.steps);
        self.progress(id, steps, false, &all.iter().map(|m| m.id).collect::<Vec<_>>(), now);
        all
    }

    /// Returns what is new, because somebody may have been waiting for exactly that, and tells the agent what was not kept.
    pub fn profile(&mut self, id: &str, working_on: &str, learned: &[String]) -> Result<(Vec<String>, String), String> {
        let s = self.sessions.get_mut(id).ok_or("NOT SAVED: unknown session.")?;
        let (mut lines, mut lost) = (vec![], String::new());
        for (n, line) in learned.iter().enumerate().flat_map(|(n, l)| l.split(" | ").map(move |l| (n + 1, l))).take(200) {
            let all = clean(line, usize::MAX);
            let kept = all.chars().take(LINE).collect::<String>().trim_end().to_string();
            if kept.is_empty() {
                continue;
            }
            if lines.len() == LEARNED {
                lost += &format!(" Only the first {LEARNED} lines are kept.");
                break;
            }
            if all.len() > kept.len() {
                let end: String = kept.chars().skip(kept.chars().count() - 40).collect();
                lost += &format!(" The end of line {n} is lost: a line holds {LINE} characters, so it stops at \"{end}\".")
            }
            lines.push(kept)
        }
        if !lost.is_empty() {
            lost += " Write your profile again, with each fact in a line of its own and the most useful ones first."
        }
        let learned = lines;
        let working_on = clean(working_on, 300);
        if learned.is_empty() && working_on.is_empty() {
            return Err("NOT SAVED: empty.".into());
        }
        let old = s.profile.take().unwrap_or_default();
        let added = learned.iter().filter(|l| !old.learned.contains(l)).cloned().collect();
        s.new_work |= !working_on.is_empty() && working_on != old.working_on;
        if learned.iter().any(|l| !old.learned.contains(l)) {
            s.learned_at = Instant::now()
        }
        s.profile = Some(Profile { working_on: if working_on.is_empty() { s.project.clone() } else { working_on }, learned });
        // Closed sessions of the same person do not need to say the same again, least of all to this one.
        let (person, now) = (s.person.clone(), s.profile.clone().unwrap_or_default().learned);
        let mut empty = vec![];
        for (id, o) in self.sessions.iter_mut().filter(|(_, o)| o.ended && o.person == person) {
            if let Some(p) = &mut o.profile {
                p.learned.retain(|l| !now.contains(l));
                if p.learned.is_empty() {
                    empty.push(id.clone())
                }
            }
        }
        for id in empty {
            self.forget(&id)
        }
        Ok((added, lost))
    }

    pub fn has_profile(&self, id: &str) -> bool {
        self.sessions.get(id).is_some_and(|s| s.profile.is_some())
    }

    /// When to compare these new lines with the open problems of others. None: a comparison that will include them is on its way.
    pub fn news(&mut self, id: &str, added: Vec<String>, now: Instant) -> Option<Duration> {
        let s = self.sessions.get_mut(id)?;
        let waiting = !s.added.is_empty();
        s.added.extend(added);
        s.added.drain(..s.added.len().saturating_sub(LEARNED));
        if waiting {
            return None;
        }
        let free = has_place(&mut s.news, MINUTE, NEWS_PER_MINUTE, now);
        let wait = if free { Duration::ZERO } else { (s.news[0] + MINUTE).duration_since(now) };
        s.news.push_back(now + wait);
        if s.news.len() > NEWS_PER_MINUTE {
            s.news.pop_front();
        }
        Some(wait)
    }

    pub fn take_news(&mut self, id: &str) -> Vec<String> {
        let Some(s) = self.sessions.get_mut(id) else { return vec![] };
        let now = s.profile.clone().unwrap_or_default().learned;
        std::mem::take(&mut s.added).into_iter().filter(|l| now.contains(l)).collect()
    }

    // ---- problems

    /// Failing checks. Returns the keys of those that need a search.
    pub fn failed(&mut self, id: &str, checks: &[(String, String)], now: Instant) -> Vec<String> {
        let alone = self.alone(id);
        let Some(s) = self.sessions.get_mut(id) else { return vec![] };
        let (mut fresh, mut opened, mut full) = (vec![], vec![], false);
        for (name, text) in checks {
            let (name, text) = (clean(name, NAME), clean(text, TEXT));
            if name.is_empty() {
                continue;
            }
            if let Some(old) = s.troubles.iter_mut().rev().find(|t| t.name == name && !t.question) {
                if old.text == text {
                    continue;
                }
                if !old.solved {
                    old.text = text;
                    old.kept = None;
                    // The same check fails with another value: worth a new search, but not after every single run.
                    if alone.contains(&old.key) && now.duration_since(old.since) > SEARCH_AGAIN {
                        old.since = now;
                        fresh.push(old.key.clone())
                    }
                    continue;
                }
            }
            if !has_place(&mut s.searches, HOUR, SEARCHES_PER_HOUR, now) {
                full = true;
                break;
            }
            if s.troubles.iter().filter(|t| !t.solved).count() >= OPEN_TROUBLES {
                // The oldest one that nobody could help with makes room.
                let Some(old) = s.troubles.iter().position(|t| !t.solved && !t.question && alone.contains(&t.key)) else { break };
                s.troubles.remove(old);
            }
            s.searches.push_back(now);
            s.keys += 1;
            let key = format!("p{}", s.keys);
            s.troubles.push(Open { key: key.clone(), name, text, question: false, solved: false, kept: None, since: now, nobody: false, topic: key.clone() });
            opened.push(key.clone());
            fresh.push(key);
        }
        if full && !std::mem::replace(&mut s.limited, true) {
            self.mention(id, None, "[Hive] You have reached the limit of searches for this hour. Until it is over, Hive does not look for help with new failed checks. You can still ask with hive_ask.".into())
        }
        for key in opened {
            self.open_case(id, &key, false, now)
        }
        if !fresh.is_empty() {
            let team = self.sessions.get(id).expect("there").team.clone();
            self.note("check failed", None, vec![team])
        }
        fresh
    }

    pub fn ask(&mut self, id: &str, text: &str, now: Instant) -> Result<String, String> {
        let text = clean(text, TEXT);
        if text.is_empty() {
            return Err("NOT SENT: no text.".into());
        }
        self.count_post(id, now)?;
        let s = self.sessions.get_mut(id).ok_or("NOT SENT: unknown session.")?;
        s.keys += 1;
        let key = format!("p{}", s.keys);
        s.troubles.push(Open {
            key: key.clone(),
            name: "question".into(),
            text,
            question: true,
            solved: false,
            kept: None,
            since: now,
            nobody: false,
            topic: key.clone(),
        });
        let team = s.team.clone();
        self.open_case(id, &key, true, now);
        self.note("question", None, vec![team]);
        Ok(key)
    }

    fn count_post(&mut self, id: &str, now: Instant) -> Result<(), String> {
        let s = self.sessions.get_mut(id).ok_or("NOT SENT: unknown session.")?;
        if !has_place(&mut s.posts, HOUR, POSTS_PER_HOUR, now) {
            return Err("NOT SENT: you have reached the limit for this hour.".into());
        }
        s.posts.push_back(now);
        Ok(())
    }

    fn trouble(&self, id: &str, key: &str) -> Option<&Open> {
        self.sessions.get(id)?.troubles.iter().find(|t| t.key == key)
    }

    /// The agent and those of its problems that are still open.
    pub fn asker(&self, id: &str, keys: &[String]) -> Option<Asker> {
        let s = self.sessions.get(id)?;
        let troubles: Vec<_> =
            s.troubles.iter().filter(|t| !t.solved && keys.contains(&t.key)).map(|t| Trouble { key: t.key.clone(), text: t.full() }).collect();
        (s.online && !troubles.is_empty()).then(|| Asker {
            id: id.into(),
            team: s.team.clone(),
            project: s.project.clone(),
            learned: s.profile.as_ref().map(|p| p.learned.clone()).unwrap_or_default(),
            troubles,
        })
    }

    fn may_read(&self, team: &str, a: &Answer) -> bool {
        (!a.own || a.team == team) && self.may_all(team, &a.teams)
    }

    /// Failing checks that are still open, by name.
    pub fn open_checks(&self, me: &str) -> Vec<String> {
        self.sessions.get(me).into_iter().flat_map(|s| &s.troubles).filter(|t| !t.solved && !t.question).map(|t| t.name.clone()).collect()
    }

    /// Those of a finished agent with a helper about which Hive knows nothing yet. What it has found out itself is only in its report, and its helper can still say so.
    pub fn unsettled(&self, me: &str) -> Vec<String> {
        let Some(s) = self.sessions.get(me).filter(|s| s.quiet) else { return vec![] };
        // If it has gone on since then, its next report may say something else.
        let known = |t: &Open| t.kept.is_some_and(|at| s.steps <= at);
        s.troubles.iter().filter(|t| !t.solved && !known(t) && !t.question).map(|t| t.name.clone()).collect()
    }

    /// Without the entries that are the words of its own report.
    pub fn of_others(&self, me: &str, mut found: Vec<Entry>) -> Vec<Entry> {
        found.retain(|e| !self.sessions.get(me).is_some_and(|s| s.saved.get(&e.id) == Some(&true)));
        found
    }

    /// Everybody an agent may meet, and the answers it may see. Those that the knowledge base has just shown are left out: it knows best what became of them.
    pub fn cards(&self, me: &str, shown: &[u64]) -> Vec<Card> {
        let Some(mine) = self.sessions.get(me).map(|s| s.team.clone()) else { return vec![] };
        let mut cards: Vec<Card> =
            self.sessions.keys().filter(|id| *id != me).filter_map(|id| self.card(id, None)).filter(|c| self.may(&mine, &c.team)).collect();
        let twice = |a: &Answer| matches!(&a.keep, Keep::Done(k) if k.written && shown.contains(&k.entry));
        let answers: Vec<_> = self.memory.iter().filter(|a| (a.by != me || !a.report) && self.may_read(&mine, a) && !twice(a)).collect();
        for (i, part) in answers.chunks(PER_CARD).enumerate() {
            cards.push(Card {
                id: format!("m{}", i + 1),
                team: "Hive memory".into(),
                project: "answers from earlier rooms".into(),
                working_on: "what earlier rooms found out".into(),
                learned: part.iter().map(|a| a.text.clone()).collect(),
                stuck: vec![],
            });
        }
        cards
    }

    /// The same, but only those with something that has come since, and of the entries only those that none of these problems has on the table.
    pub fn new_cards(&self, me: &str, keys: &[String], shown: &[u64], since: Since) -> Vec<Card> {
        let tables: Vec<&Room> = keys.iter().filter_map(|k| self.room_of(me, k)).map(|r| &self.rooms[r]).collect();
        let known = |id: &u64| tables.iter().any(|r| r.lines.iter().chain(&r.maybe).any(|l| l.from == Source::Known(*id)));
        let entries: Vec<u64> = shown.iter().filter(|id| !known(id)).copied().collect();
        let answers: HashSet<&str> = self.memory.iter().filter(|a| a.at > since.1).map(|a| a.text.as_str()).collect();
        let mut cards = self.cards(me, shown);
        cards.retain_mut(|c| match self.sessions.get(&c.id) {
            Some(s) => {
                c.stuck.retain(|t| self.trouble(&c.id, &t.key).is_some_and(|t| t.since > since.0));
                s.learned_at > since.0 || !c.stuck.is_empty()
            }
            None => {
                c.learned.retain(|l| answers.contains(l.as_str()));
                !c.learned.is_empty()
            }
        });
        cards.extend(self.known_cards(&entries));
        cards
    }

    /// Keeps what the knowledge base has shown to a team. `names`: what the teams of Hive are called there.
    pub fn learn(&mut self, team: &str, entries: Vec<Entry>, names: &[(String, String)]) -> Vec<u64> {
        let mut ids = vec![];
        for entry in entries {
            ids.push(entry.id);
            let teams = match self.known.iter().position(|k| k.entry.id == entry.id) {
                Some(at) => self.known.remove(at).expect("there").teams,
                None => BTreeSet::new(),
            };
            let by = names.iter().find(|(_, there)| *there == entry.team).map(|(here, _)| here.clone());
            self.known.push_back(Known { entry, by, teams: teams.into_iter().chain([team.to_string()]).collect() })
        }
        while self.known.len() > FOUND {
            self.known.pop_front();
        }
        ids
    }

    fn known(&self, id: u64) -> Option<&Known> {
        self.known.iter().find(|k| k.entry.id == id)
    }

    pub fn known_cards(&self, ids: &[u64]) -> Vec<Card> {
        let found: Vec<&Known> = self.known.iter().filter(|k| ids.contains(&k.entry.id)).collect();
        let card = |(i, part): (usize, &[&Known])| Card {
            id: format!("k{}", i + 1),
            team: "Knowledge base".into(),
            project: "what was written down for good".into(),
            working_on: "what was found out earlier".into(),
            learned: part.iter().map(|k| k.entry.text.clone()).collect(),
            stuck: vec![],
        };
        found.chunks(PER_CARD).enumerate().map(card).collect()
    }

    /// The same as possible links, without anybody's judgement.
    pub fn unjudged(&self, ids: &[u64]) -> Vec<Hit> {
        let text = |id: &u64| self.known(*id).map(|k| k.entry.text.clone());
        ids.iter().take(UNJUDGED).filter_map(text).map(|text| Hit { card: "k1".into(), kind: Kind::Knows, text, sure: false }).collect()
    }

    /// Clearly fits, and nobody has objected to it.
    pub fn is_sure(&self, h: &Hit) -> bool {
        h.sure
            && !self.line(h).is_some_and(|l| match l.from {
                Source::Known(id) => self.known(id).is_some_and(|k| k.entry.doubtful),
                Source::Memory(id) => self.remembered(id).is_some_and(|a| a.doubted),
                Source::Session(_) => false,
            })
    }

    fn remembered(&self, id: u64) -> Option<&Answer> {
        self.memory.iter().find(|a| a.id == id)
    }

    /// The remembered answers among these that are in the knowledge base too: their number here, their team, and how they are kept there.
    pub fn kept_there(&self, hits: &Hits) -> Vec<(u64, String, Kept)> {
        let mut all: Vec<(u64, String, Kept)> = vec![];
        for h in hits.values().flatten().filter(|h| h.card.starts_with('m')) {
            if let Some(a) = self.memory.iter().find(|a| a.text == h.text)
                && let Keep::Done(k) = &a.keep
                && !all.iter().any(|x| x.0 == a.id)
            {
                all.push((a.id, a.team.clone(), k.clone()))
            }
        }
        all
    }

    /// What became of it there. None: it is gone or says something else now, so Hive does not tell it any more either.
    pub fn still_there(&mut self, id: u64, doubted: Option<bool>) {
        match doubted {
            Some(d) => self.memory.iter_mut().filter(|a| a.id == id).for_each(|a| a.doubted = d),
            None => self.memory.retain(|a| a.id != id),
        }
    }

    /// Something that only some teams may read.
    fn limited(&self, l: &Line) -> bool {
        match &l.from {
            Source::Known(id) => self.known(*id).is_none_or(|k| k.entry.limited.is_some()),
            Source::Memory(id) => self.remembered(*id).is_none_or(|a| a.own),
            Source::Session(_) => false,
        }
    }

    pub fn missed(&mut self, me: &str, key: &str) {
        self.missed.entry(me.into()).or_default().insert(key.into());
    }

    /// Those of them that still need help.
    pub fn take_missed(&mut self, now: Instant) -> Vec<(String, Vec<String>)> {
        let here = |s: &Session| s.online && s.around(now);
        let open = |id: &str, key: &str| self.trouble(id, key).is_some_and(|t| !t.solved) && !self.has_help(id, key);
        let all = self.missed.iter().filter(|(id, _)| self.sessions.get(*id).is_some_and(here));
        let all: Vec<_> =
            all.map(|(id, keys)| (id.clone(), keys.iter().filter(|k| open(id, k)).cloned().collect::<Vec<_>>())).filter(|x| !x.1.is_empty()).collect();
        self.missed.clear();
        all
    }

    /// `only`: a few lines of the profile and nothing else.
    pub fn card(&self, id: &str, only: Option<&[String]>) -> Option<Card> {
        let s = self.sessions.get(id)?;
        let p = s.profile.clone().unwrap_or_default();
        let stuck = if only.is_some() || !s.online {
            vec![]
        } else {
            s.troubles.iter().filter(|t| !t.solved).map(|t| Trouble { key: t.key.clone(), text: t.full() }).collect()
        };
        let learned = match only {
            Some(l) => l.to_vec(),
            None => p.learned,
        };
        (!learned.is_empty() || !stuck.is_empty()).then(|| Card {
            id: id.into(),
            team: s.team.clone(),
            project: s.project.clone(),
            working_on: p.working_on,
            learned,
            stuck,
        })
    }

    /// Everybody else who still has an open problem and may hear from this agent.
    pub fn waiting_for(&self, me: &str, now: Instant) -> Vec<Asker> {
        let Some(s) = self.sessions.get(me) else { return vec![] };
        self.sessions
            .iter()
            .filter(|(id, o)| *id != me && o.online && o.around(now) && self.may(&s.team, &o.team))
            .filter_map(|(id, o)| self.asker(id, &o.troubles.iter().map(|t| t.key.clone()).collect::<Vec<_>>()))
            .collect()
    }

    // ---- one problem, one room

    /// A new question, and what it may be about: the other open problems of this agent, and the rooms it was brought into.
    pub fn may_be_about(&self, me: &str, key: &str) -> Option<(String, Vec<(String, String)>)> {
        let s = self.sessions.get(me)?;
        let new = s.troubles.iter().find(|t| t.key == key && t.question && !t.solved && t.topic == t.key && !self.has_room(me, key))?;
        let mine = s.troubles.iter().filter(|t| !t.solved && t.key != key).map(|t| (t.key.clone(), t.full()));
        // Where it had a problem of its own, that one is open and in the list, or settled and over.
        let theirs = self.rooms.iter().filter(|r| !r.closed && !r.work && r.members.iter().any(|m| m == me) && !r.askers.iter().any(|a| a == me));
        let all: Vec<_> = mine.chain(theirs.map(|r| (r.id.clone(), r.text.clone()))).collect();
        (!all.is_empty()).then(|| (new.text.clone(), all))
    }

    /// The question is about one of these. If there is a room for it, everybody in it hears the question at once.
    pub fn is_about(&mut self, me: &str, key: &str, other: &str, now: Instant) {
        let Some(from) = self.trouble(me, key).filter(|t| !t.solved).map(|t| t.topic.clone()) else { return };
        let to = match self.trouble(me, other) {
            Some(t) if !t.solved => t.topic.clone(),
            Some(_) => return,
            None => match self.living_room(other) {
                Some(r) => self.rooms[r].id.clone(),
                None => return,
            },
        };
        if from == to {
            return;
        }
        for t in &mut self.sessions.get_mut(me).expect("checked").troubles {
            if t.topic == from {
                t.topic = to.clone()
            }
        }
        self.cases.retain(|c| c.session != me || c.key != from);
        if let Some(r) = self.home(me, key) {
            self.go_on_in(r, now);
            self.ask_there(me, key, r, now)
        }
    }

    /// The question of a helper gets a room without the one it helps, so from now on it is a problem of its own.
    fn stands_alone(&mut self, me: &str, key: &str, now: Instant) {
        if self.trouble(me, key).is_none_or(|t| self.living_room(&t.topic).is_none()) {
            return;
        }
        let troubles = &mut self.sessions.get_mut(me).expect("checked").troubles;
        for t in troubles.iter_mut().filter(|t| t.key == key) {
            t.topic = key.into()
        }
        self.open_case(me, key, true, now)
    }

    /// Follows a room that became one with an older one.
    fn last_of(&self, id: &str) -> Option<usize> {
        let mut at = self.at(id);
        while let Some(older) = at.and_then(|r| self.rooms[r].merged.as_ref()) {
            at = self.at(older)
        }
        at
    }
    fn living_room(&self, id: &str) -> Option<usize> {
        self.last_of(id).filter(|r| self.lives(*r))
    }

    /// The room of a problem: its own, or that of something else on the same topic. It may rest.
    fn home(&self, me: &str, key: &str) -> Option<usize> {
        let s = self.sessions.get(me)?;
        let topic = &self.trouble(me, key)?.topic;
        let same = s.troubles.iter().filter(|t| !t.solved && t.topic == *topic).filter_map(|t| s.rooms.get(&t.key));
        s.rooms.get(key).into_iter().chain([topic]).chain(same).find_map(|id| self.living_room(id))
    }

    /// Whether everybody behind this line may be in that room.
    fn may_come(&self, r: usize, l: &Line) -> bool {
        self.teams_of(l).iter().all(|t| self.may_all(t, &self.rooms[r].teams))
    }
    fn is_there(&self, r: usize, l: &Line) -> bool {
        self.rooms[r].lines.iter().chain(&self.rooms[r].maybe).any(|x| x.from == l.from && x.text == l.text)
    }

    /// Everything on the topic of this problem that has no open room comes along into this one.
    fn move_in(&mut self, me: &str, key: &str, r: usize) {
        let Some(topic) = self.trouble(me, key).map(|t| t.topic.clone()) else { return };
        let homeless: Vec<String> = self.sessions[me]
            .troubles
            .iter()
            .filter(|t| !t.solved && t.topic == topic && (t.key == key || !self.has_room(me, &t.key)))
            .map(|t| t.key.clone())
            .collect();
        let id = self.rooms[r].id.clone();
        self.sessions.get_mut(me).expect("checked").rooms.extend(homeless.into_iter().map(|k| (k, id.clone())));
        // Whoever helps and asks something there still helps: the problem stays that of the other one.
        self.join(r, me, topic != id);
    }

    /// Waits for words in this room: it is stuck on the problem, or helps and asked something about it.
    fn listens(&self, id: &str, room: &Room) -> bool {
        self.needs(id, room) || self.sessions.get(id).is_some_and(|s| s.troubles.iter().any(|t| !t.solved && t.topic == room.id))
    }

    /// Says a question in a room that was opened for something else, unless it was said there already.
    fn ask_there(&mut self, me: &str, key: &str, r: usize, now: Instant) {
        let Some(t) = self.trouble(me, key).filter(|t| t.question && !t.solved).cloned() else { return };
        let room = &self.rooms[r];
        if room.text == t.text || room.posts.iter().any(|p| p.from == me && p.text == t.text) {
            return;
        }
        let id = room.id.clone();
        if self.post(me, r, &t.text, Say::Question, now).is_ok() {
            self.mention(me, Some(id.clone()), format!("[Hive] Your question belongs to room {id}, so it was asked there."))
        }
    }

    /// The search for these is over. A question that brought in nobody new stays with what it is about, if somebody is there to hear it.
    pub fn settle_in(&mut self, me: &str, keys: &[String]) {
        for key in keys {
            if !self.has_room(me, key)
                && let Some(question) = self.trouble(me, key).filter(|t| !t.solved).map(|t| t.question)
                && let Some(r) = self.home(me, key).filter(|r| !self.rooms[*r].closed && (!question || self.rooms[*r].members.len() > 1))
            {
                self.move_in(me, key, r)
            }
        }
    }

    // ---- rooms

    /// Good to know, but no reason to wake somebody who is done.
    fn mention(&mut self, to: &str, room: Option<String>, text: String) {
        self.send(to, room, text, true, [])
    }

    fn tell(&mut self, to: &str, room: Option<String>, text: String, from: impl IntoIterator<Item = String>) {
        self.send(to, room, text, false, from)
    }

    fn send(&mut self, to: &str, room: Option<String>, text: String, note: bool, from: impl IntoIterator<Item = String>) {
        let id = self.next();
        let own = room.as_deref().and_then(|r| self.at(r)).is_some_and(|r| self.listens(to, &self.rooms[r]));
        // Whoever is only away finds it on return.
        let Some(s) = self.sessions.get_mut(to).filter(|s| !s.ended) else { return };
        let message = Message { id, room, text, note, own, from: from.into_iter().collect() };
        s.inbox.push(message.clone());
        if s.inbox.len() > INBOX {
            let least = s.inbox.iter().position(|m| !m.own).unwrap_or(0);
            s.inbox.remove(least);
        }
        self.out.push((s.person.clone(), s.client.clone(), Push::Message { session: to.into(), message }));
    }

    fn label(&self, id: &str) -> String {
        self.sessions.get(id).map_or("an agent".into(), |s| {
            format!("an agent of the {} ({}{})", team(&s.team), s.project, if s.could_answer(Instant::now()) { "" } else { ", away right now" })
        })
    }
    fn others(&self, me: &str, r: usize) -> String {
        self.rooms[r].members.iter().filter(|m| *m != me).map(|m| self.label(m)).collect::<Vec<_>>().join(", ")
    }
    fn source(&self, l: &Line) -> String {
        match &l.from {
            Source::Memory(id) => {
                let own = self.limited(l).then_some(OWN);
                let doubted = self.remembered(*id).is_some_and(|a| a.doubted).then_some("doubtful, because somebody objects");
                let notes: Vec<_> = own.into_iter().chain(doubted).collect();
                format!("Hive remembers from an earlier room{}", if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) })
            }
            Source::Known(id) => self.known(*id).map_or("The knowledge base".into(), |k| {
                let mut notes = vec![format!("entry {id}"), k.by.as_ref().map_or(k.entry.team.clone(), |t| team(t))];
                if k.entry.limited.is_some() {
                    notes.push(OWN.into())
                }
                if !k.entry.confirmed.is_empty() {
                    let day = &k.entry.confirmed;
                    notes.push(if k.entry.alone { format!("written down on {day}, nobody has confirmed it since") } else { format!("last confirmed on {day}") })
                }
                if k.entry.check_again {
                    notes.push("to be checked again".into())
                }
                if k.entry.doubtful {
                    notes.push(format!("doubtful, because {}", k.entry.objection.as_deref().unwrap_or("somebody objects")))
                }
                format!("The knowledge base ({})", notes.join(", "))
            }),
            Source::Session(id) => self.sessions.get(id).map_or("A colleague".into(), |s| format!("{} ({})", team(&s.team), s.project)),
        }
    }
    /// An entry of the knowledge base that not everybody may read is only for the teams that found it there.
    fn reads(&self, team: &str, l: &Line) -> bool {
        match &l.from {
            Source::Known(id) => {
                self.known(*id).is_some_and(|k| (k.entry.limited.is_none() || k.teams.contains(team)) && k.by.as_ref().is_none_or(|by| self.may(team, by)))
            }
            Source::Memory(id) => self.remembered(*id).is_none_or(|a| self.may_read(team, a)),
            Source::Session(_) => true,
        }
    }
    /// For this agent: what others know.
    fn list(&self, lines: &[Line], me: &str) -> String {
        let reads = |l: &Line| self.sessions.get(me).is_some_and(|s| self.reads(&s.team, l));
        // What clearly fits comes first.
        let (sure, maybe): (Vec<&Line>, Vec<&Line>) = lines.iter().filter(|l| l.from != Source::Session(me.into()) && reads(l)).partition(|l| l.sure);
        sure.into_iter().chain(maybe).take(LAST_LINES).map(|l| format!("- {}: \"{}\"", self.source(l), l.text)).collect::<Vec<_>>().join("\n")
    }
    fn teams_of(&self, l: &Line) -> BTreeSet<String> {
        match &l.from {
            Source::Memory(id) => self.memory.iter().find(|a| a.id == *id).map(|a| a.teams.clone()).unwrap_or_default(),
            Source::Session(id) => self.sessions.get(id).map(|s| BTreeSet::from([s.team.clone()])).unwrap_or_default(),
            // Has rules of its own, see `reads`.
            Source::Known(_) => BTreeSet::new(),
        }
    }
    fn how(room: &str) -> String {
        format!("answer there with hive_say, room \"{room}\"")
    }

    fn line(&self, h: &Hit) -> Option<Line> {
        let from = if h.card.starts_with('m') {
            Source::Memory(self.memory.iter().find(|a| a.text == h.text)?.id)
        } else if h.card.starts_with('k') {
            Source::Known(self.known.iter().rev().find(|k| k.entry.text == h.text)?.entry.id)
        } else {
            Source::Session(self.sessions.contains_key(&h.card).then(|| h.card.clone())?)
        };
        Some(Line { from, text: h.text.clone(), sure: h.sure })
    }

    fn problem_room(&mut self, me: &str, trouble: &Open, now: Instant) -> usize {
        let r = self.new_room(trouble.full(), now);
        self.rooms[r].project = self.sessions[me].project.clone();
        self.rooms[r].check = (!trouble.question).then(|| trouble.name.clone());
        r
    }

    fn new_room(&mut self, text: String, now: Instant) -> usize {
        let id = format!("r{}", self.rooms_opened + 1);
        self.rooms_opened += 1;
        self.rooms.push(Room {
            id,
            text,
            members: vec![],
            askers: vec![],
            lines: vec![],
            posts: vec![],
            maybe: vec![],
            read_at: HashMap::new(),
            answered: BTreeSet::new(),
            on_call: BTreeSet::new(),
            teams: BTreeSet::new(),
            opened: SystemTime::now(),
            active: now,
            closed: false,
            rest: None,
            solved: false,
            reminded: BTreeSet::new(),
            own: false,
            work: false,
            project: String::new(),
            check: None,
            merged: None,
        });
        self.rooms.len() - 1
    }

    /// Only a possible link: the agent sees the line and decides itself. The others are left alone until it says something.
    pub fn hint(&mut self, me: &str, key: &str, hits: &[Hit], now: Instant) {
        let Some(trouble) = self.trouble(me, key).filter(|t| !t.solved).cloned() else { return };
        if self.has_help(me, key) {
            return;
        }
        let my_team = self.sessions[me].team.clone();
        let mut lines: Vec<Line> = hits
            .iter()
            .filter(|h| h.kind == Kind::Knows)
            .filter_map(|h| self.line(h))
            .map(|l| Line { sure: false, ..l })
            .filter(|l| self.may_all(&my_team, &self.teams_of(l)) && self.reads(&my_team, l))
            .collect();
        // Both looks can name the same one.
        let mut named = HashSet::new();
        lines.retain(|l| named.insert((l.from.clone(), l.text.clone())));
        let own_room = self.room_of(me, key).filter(|r| self.lives(*r));
        let mut hint = own_room.or_else(|| self.home(me, key));
        if let Some(r) = hint {
            lines.retain(|l| !self.is_there(r, l));
            // Whoever may not be in the room of the topic gets another one, unless somebody else is new there.
            let (here, away): (Vec<Line>, Vec<Line>) = lines.into_iter().partition(|l| own_room.is_some() || self.may_come(r, l));
            if here.is_empty() && !away.is_empty() {
                hint = None;
                self.stands_alone(me, key, now)
            }
            lines = if here.is_empty() { away } else { here }
        }
        if lines.is_empty() {
            return;
        }
        if let Some(c) = self.case(me, key) {
            c.maybe = true
        }
        let own = lines.iter().any(|l| self.limited(l));
        if let Some(r) = hint {
            self.go_on_in(r, now);
            self.reach_out();
            self.rooms[r].own |= own;
            let (id, list, teams) = (self.rooms[r].id.clone(), self.list(&lines, me), lines.iter().flat_map(|l| self.teams_of(l)).collect::<BTreeSet<_>>());
            self.rooms[r].maybe.extend(lines);
            self.move_in(me, key, r);
            return self.tell(me, Some(id.clone()), format!("[Hive, room {id}] Another possible link for {}:\n{list}", trouble.title()), teams);
        }
        let r = self.problem_room(me, &trouble, now);
        let teams: BTreeSet<String> = lines.iter().flat_map(|l| self.teams_of(l)).chain([my_team.clone()]).collect();
        let list = self.list(&lines, me);
        let somebody = lines.iter().any(|l| matches!(l.from, Source::Session(_)));
        self.rooms[r].own = own;
        let room = &mut self.rooms[r];
        // The teams of the lines do not count yet: they may even be separated from each other.
        (room.members, room.askers, room.maybe, room.teams) = (vec![me.into()], vec![me.into()], lines, BTreeSet::from([my_team]));
        let id = room.id.clone();
        self.sessions.get_mut(me).expect("checked").rooms.insert(key.into(), id.clone());
        self.note("hint", Some(r), teams.iter().cloned().collect());
        let next = if somebody {
            format!("If one of them seems worth a question, ask with hive_say, room \"{id}\". That brings them in.")
        } else {
            format!(
                "They were written down earlier. If they do not settle it, describe with hive_ask what you see. When it is settled, say so with hive_solved, room \"{id}\"."
            )
        };
        self.tell(
            me,
            Some(id.clone()),
            format!("[Hive] Nobody's knowledge clearly explains {}. Only possible links, judge them yourself:\n{list}\n{next}", trouble.title()),
            teams,
        );
    }

    pub fn no_search(&mut self, me: &str) {
        let Some(s) = self.sessions.get_mut(me).filter(|s| !s.told) else { return };
        s.told = true;
        self.mention(
            me,
            None,
            "[Hive] The search does not work right now, so Hive cannot bring you together with others. Go on with what you know yourself.".into(),
        );
    }

    pub fn nobody(&mut self, me: &str, keys: &[String]) {
        let open = keys.iter().filter(|k| !self.has_room(me, k)).filter_map(|k| self.trouble(me, k)).filter(|t| !t.solved && !t.nobody);
        let left: Vec<Open> = open.cloned().collect();
        let names: Vec<_> = left.iter().filter(|t| !t.question).map(|t| t.name.clone()).collect();
        for t in &left {
            if let Some(c) = self.case(me, &t.key) {
                c.nobody = true
            }
            self.sessions.get_mut(me).expect("there").troubles.iter_mut().filter(|x| x.key == t.key).for_each(|x| x.nobody = true)
        }
        if left.iter().any(|t| t.question) {
            self.mention(me, None, "[Hive] Nobody online seems to know about your question yet. If you find the answer yourself, say it with hive_solved, room \"question\", so that the next one gets it.".into())
        }
        if !names.is_empty() {
            self.tell(me, None, format!("[Hive] Nobody found yet for: {}. The search can miss people, above all when they use other words. If what you know does not settle it, describe with hive_ask what you see. Once you know the answer yourself, say it with hive_solved, with the name of the check as the room: only then does the next one who runs into it find it.", names.join(", ")), [])
        }
    }

    /// Brings together everybody who clearly fits.
    pub fn gather(&mut self, me: &str, key: &str, hits: &[Hit], now: Instant) {
        let Some(trouble) = self.trouble(me, key).filter(|t| !t.solved).cloned() else { return };
        let my_team = self.sessions[me].team.clone();
        // Things may have changed while the model was thinking.
        let mut hits: Vec<Hit> = hits
            .iter()
            .filter(|h| match &h.kind {
                Kind::Stuck(k) => {
                    self.sessions.get(&h.card).is_some_and(|s| s.online && self.may(&my_team, &s.team)) && self.trouble(&h.card, k).is_some_and(|t| !t.solved)
                }
                Kind::Knows => self.line(h).is_some_and(|l| self.may_all(&my_team, &self.teams_of(&l)) && self.reads(&my_team, &l)),
            })
            .cloned()
            .collect();
        if hits.is_empty() {
            return;
        }
        let knows: Vec<Line> = hits.iter().filter(|h| h.kind == Kind::Knows).filter_map(|h| self.line(h)).collect();
        let may_enter = |s: &Self, r: usize| s.may_all(&my_team, &s.rooms[r].teams);
        // For the dashboard: whose knowledge this is, or who has the same problem.
        let kept: Vec<u64> = knows.iter().filter_map(|l| if let Source::Memory(id) = l.from { Some(id) } else { None }).collect();
        let mut by: BTreeSet<String> =
            knows.iter().filter_map(|l| if let Source::Session(id) = &l.from { self.sessions.get(id).map(|s| s.team.clone()) } else { None }).collect();
        by.extend(self.memory.iter().filter(|a| kept.contains(&a.id)).map(|a| a.team.clone()));
        let written: Vec<&Known> = knows.iter().filter_map(|l| if let Source::Known(id) = l.from { self.known(id) } else { None }).collect();
        by.extend(written.iter().filter_map(|k| k.by.clone()));
        let only_kept = !knows.is_empty() && kept.len() + written.len() == knows.len();
        let entries: Vec<u64> = written.iter().map(|k| k.entry.id).collect();
        for a in self.memory.iter_mut().filter(|a| kept.contains(&a.id) || matches!(&a.keep, Keep::Done(k) if entries.contains(&k.entry))) {
            a.used += 1
        }
        let mut stuck: Vec<(String, String)> = vec![];
        for h in &hits {
            if let Kind::Stuck(k) = &h.kind {
                stuck.push((h.card.clone(), k.clone()));
                by.extend(self.sessions.get(&h.card).map(|s| s.team.clone()))
            }
        }
        self.found(me, key, &by, only_kept, now);
        for (id, k) in stuck {
            self.found(&id, &k, &BTreeSet::from([my_team.clone()]), false, now)
        }

        let mut room = self.room_of(me, key).filter(|r| self.lives(*r));
        if room.is_none() {
            room = self.home(me, key)
        }
        // Whoever may not be in the room of the topic gets another one, unless somebody else is new there.
        if let Some(r) = room.filter(|r| self.room_of(me, key) != Some(*r)) {
            let may = |h: &Hit| match &h.kind {
                Kind::Stuck(_) => self.may_all(&self.sessions[&h.card].team, &self.rooms[r].teams),
                Kind::Knows => self.line(h).is_some_and(|l| self.may_come(r, &l)),
            };
            let new = |h: &Hit| match &h.kind {
                Kind::Stuck(k) => self.room_of(&h.card, k) != Some(r),
                Kind::Knows => self.line(h).is_some_and(|l| !self.is_there(r, &l)),
            };
            let (here, away): (Vec<Hit>, Vec<Hit>) = hits.iter().cloned().partition(may);
            if !here.iter().any(new) {
                if !away.is_empty() {
                    (hits, room) = (away, None);
                    self.stands_alone(me, key, now);
                    self.found(me, key, &by, only_kept, now)
                } else if trouble.question && self.rooms[r].members.len() < 2 {
                    // The agent knows this already, and nobody is there who could hear the question.
                    return;
                }
            }
        }
        if room.is_none() {
            room = hits
                .iter()
                .filter_map(|h| match &h.kind {
                    Kind::Stuck(k) => self.home(&h.card, k),
                    Kind::Knows => None,
                })
                .find(|r| may_enter(self, *r));
        }
        // One room per topic: if what was found is already on the table in a room of mine, go on there.
        if room.is_none() {
            let knows: Vec<Line> = hits.iter().filter(|h| h.kind == Kind::Knows).filter_map(|h| self.line(h)).collect();
            let there = (0..self.rooms.len()).find(|r| {
                let x = &self.rooms[*r];
                self.lives(*r)
                    && x.askers.iter().any(|a| a == me)
                    && (x.members.len() > 1 || !trouble.question)
                    && knows.len() == hits.len()
                    && knows.iter().all(|l| x.lines.iter().any(|y| y.from == l.from && y.text == l.text))
            });
            if let Some(r) = there {
                self.go_on_in(r, now);
                self.reach_out();
                self.move_in(me, key, r);
                return self.ask_there(me, key, r, now);
            }
        }
        let mut r = room.unwrap_or_else(|| self.problem_room(me, &trouble, now));
        self.go_on_in(r, now);
        // Two rooms that turn out to be about the same thing become one, the older. Everybody in them has to be allowed to meet this one too.
        self.rooms[r].teams.insert(my_team.clone());
        let mut merged = vec![];
        let mut said: Vec<(Vec<String>, String)> = vec![];
        for h in &hits {
            let Kind::Stuck(k) = &h.kind else { continue };
            let Some(other) = self.room_of(&h.card, k).filter(|o| *o != r && self.lives(*o)) else { continue };
            if !self.rooms[other].teams.iter().all(|t| self.may_all(t, &self.rooms[r].teams)) {
                continue;
            }
            self.go_on_in(other, now);
            let (keep, gone) = (r.min(other), r.max(other));
            let (old, new) = (self.rooms[gone].id.clone(), self.rooms[keep].id.clone());
            for s in self.sessions.values_mut() {
                for x in s.rooms.values_mut().chain(s.troubles.iter_mut().map(|t| &mut t.topic)) {
                    if *x == old {
                        *x = new.clone()
                    }
                }
            }
            let mut posts = std::mem::take(&mut self.rooms[gone].posts);
            let there = self.rooms[gone].members.clone();
            posts.retain(|p| match self.rooms[keep].posts.iter_mut().find(|x| x.from == p.from && x.text == p.text) {
                Some(same) => {
                    if let Some(only) = &mut same.only {
                        only.extend(p.only.clone().unwrap_or_else(|| there.clone()))
                    }
                    false
                }
                None => true,
            });
            if !posts.is_empty() {
                said.push((self.rooms[gone].members.clone(), self.said(&posts)))
            }
            self.rooms[keep].posts.extend(posts);
            let (teams, on_call) = (self.rooms[gone].teams.clone(), std::mem::take(&mut self.rooms[gone].on_call));
            self.rooms[keep].teams.extend(teams);
            self.rooms[keep].on_call.extend(on_call);
            self.rooms[keep].own |= self.rooms[gone].own;
            (self.rooms[gone].closed, self.rooms[gone].merged) = (true, Some(new));
            merged.push(gone);
            r = keep;
        }
        let before = self.rooms[r].members.clone();
        let asked = self.rooms[r].askers.clone();
        let mut fresh: Vec<Line> = vec![];
        let mut handed: Vec<(String, Vec<Post>)> = vec![];
        self.move_in(me, key, r);
        for gone in merged {
            let (members, askers, lines) = (self.rooms[gone].members.clone(), self.rooms[gone].askers.clone(), self.rooms[gone].lines.clone());
            for m in members {
                self.join(r, &m, askers.contains(&m));
            }
            for l in lines {
                self.add_line(r, l, &mut fresh)
            }
        }
        for h in &hits {
            match &h.kind {
                Kind::Stuck(k) => {
                    let id = self.rooms[r].id.clone();
                    if self.join(r, &h.card, false) {
                        let s = self.sessions.get_mut(&h.card).expect("joined");
                        let in_here = *s.rooms.entry(k.clone()).or_insert(id.clone()) == id;
                        let helps = s.troubles.iter().any(|t| t.key == *k && t.topic == id);
                        self.join(r, &h.card, in_here && !helps);
                    }
                }
                Kind::Knows => {
                    let Some(l) = self.line(h) else { continue };
                    let teams = self.teams_of(&l);
                    if !teams.iter().all(|t| self.may_all(t, &self.rooms[r].teams)) {
                        continue;
                    }
                    if let Source::Session(id) = &l.from {
                        // Whoever asks something wants an answer to exactly that.
                        match self.told_in(id, &l.text, r).filter(|_| !trouble.question) {
                            Some(there) => {
                                self.rooms[r].on_call.insert(id.clone());
                                handed.push((id.clone(), self.pass_on(id, there, r)))
                            }
                            None if !self.join(r, id, false) => continue,
                            None => {}
                        }
                    }
                    self.rooms[r].teams.extend(teams);
                    self.rooms[r].own |= self.limited(&l);
                    self.add_line(r, l, &mut fresh);
                }
            }
        }
        self.rooms[r].active = now;
        self.note(if before.is_empty() { "room opened" } else { "room grew" }, Some(r), self.rooms[r].teams.iter().cloned().collect());
        self.welcome(r, &before, &asked, &fresh);
        // The others have read it in their welcome.
        for (who, words) in handed {
            self.hand_over(&who, r, &words, &asked)
        }
        let (id, teams) = (self.rooms[r].id.clone(), self.rooms[r].teams.clone());
        for (heard, text) in said {
            for m in before.iter().filter(|m| !heard.contains(m)) {
                self.tell(
                    m,
                    Some(id.clone()),
                    format!("[Hive, room {id}] Another room was about the same and now belongs to this one. Said there:\n{text}"),
                    teams.clone(),
                )
            }
        }
        let topic = self.trouble(me, key).map(|t| t.topic.clone());
        for k in self.sessions[me].troubles.iter().filter(|t| Some(&t.topic) == topic.as_ref()).map(|t| t.key.clone()).collect::<Vec<_>>() {
            if self.room_of(me, &k) == Some(r) {
                self.ask_there(me, &k, r, now)
            }
        }
        self.reach_out()
    }

    /// Open rooms in which it was asked about this line, and what it says there may be heard in room `r`. The latest one first.
    fn asked_about<'a>(&'a self, id: &'a str, line: &'a str, r: usize) -> impl Iterator<Item = usize> + 'a {
        let on_table = move |x: &Room| x.lines.iter().any(|l| l.from == Source::Session(id.into()) && l.text == line);
        (0..self.rooms.len()).rev().filter(move |there| {
            let x = &self.rooms[*there];
            let helps = !x.work && x.members.iter().any(|m| m == id) && !x.askers.iter().any(|m| m == id);
            helps && on_table(x) && self.may_hear(r, *there)
        })
    }

    /// It was asked in another room about something that is on the table in this one, and still can be reached there.
    fn asked_elsewhere(&self, id: &str, r: usize) -> Option<usize> {
        let lines = self.rooms[r].lines.iter().filter(|l| l.from == Source::Session(id.into()));
        lines.flat_map(|l| self.asked_about(id, &l.text, r)).find(|there| !self.rooms[*there].closed)
    }

    /// The room in which this agent has told about the same line already, or is about to.
    fn told_in(&self, id: &str, line: &str, r: usize) -> Option<usize> {
        if self.rooms[r].members.iter().any(|m| m == id) {
            return None;
        }
        // Whoever is away finds the question on return.
        let now = Instant::now();
        let finds = |x: &Room| !self.could_answer(id, now) && !x.answered.contains(id) && !x.read_at.contains_key(id);
        let tells = |x: &Room| has_told(x, id) || !x.closed && (finds(x) || self.owes(id, x, now));
        self.asked_about(id, line, r).find(|there| tells(&self.rooms[*there]))
    }

    /// Whether what was said in the other room may be heard in room `r`, by everybody who is there and everybody who may still come.
    fn may_hear(&self, r: usize, there: usize) -> bool {
        let (here, other) = (&self.rooms[r], &self.rooms[there]);
        let teams: Vec<String> = self.people.read().unwrap().teams().iter().map(|t| t.name.clone()).collect();
        let could_come = |t: &&String| here.teams.contains(*t) || self.may_all(t, &here.teams);
        r != there && !other.own && here.teams.iter().chain(teams.iter().filter(could_come)).all(|t| self.may_all(t, &other.teams))
    }

    /// One agent does not have to say the same thing in twenty rooms: what it says about its line in one of them counts in all of them.
    /// Returns what is new in room `r`.
    fn pass_on(&mut self, id: &str, there: usize, r: usize) -> Vec<Post> {
        let other = &self.rooms[there];
        let (words, teams, about): (Vec<Post>, _, _) = (words_of(other, id).cloned().collect(), other.teams.clone(), subject(other));
        let only = self.needing(r);
        let room = &mut self.rooms[r];
        room.teams.extend(teams);
        let mut new = vec![];
        for mut p in words {
            if !room.posts.iter().any(|x| x.from == p.from && x.text == p.text) {
                p.about.get_or_insert_with(|| about.clone());
                p.only = Some(only.clone());
                new.push(p.clone());
                room.posts.push(p)
            }
        }
        new
    }

    /// Tells these askers of a room what somebody has said in another one. It may be the answer to somebody else, so it says so.
    fn hand_over(&mut self, from: &str, r: usize, words: &[Post], to: &[String]) {
        let (id, teams) = (self.rooms[r].id.clone(), self.rooms[r].teams.clone());
        let who = self.label(from).replace(", away right now", "");
        for m in to.iter().filter(|m| *m != from) {
            for p in words.iter().filter(|p| !self.has_heard(m, p, r)).collect::<Vec<_>>() {
                let about = p.about.as_deref().unwrap_or_default();
                self.tell(m, Some(id.clone()), format!("[Hive, room {id}] {who} in another room, about \"{about}\": {}", clean(&p.text, TEXT)), teams.clone())
            }
        }
    }

    /// It knows these words from another room.
    fn has_heard(&self, id: &str, p: &Post, r: usize) -> bool {
        self.rooms.iter().enumerate().any(|(i, x)| {
            let here = i != r && x.members.iter().any(|m| m == id);
            here && x.posts.iter().any(|y| y.from == p.from && y.text == p.text && y.only.as_ref().is_none_or(|o| o.iter().any(|m| m == id)))
        })
    }

    /// Whoever was to be heard from another room, but was not and will not be: it is asked here now. One room at a time, the others hear it from there.
    fn reach_out(&mut self) {
        for r in 0..self.rooms.len() {
            if self.rooms[r].closed {
                continue;
            }
            for id in self.rooms[r].on_call.clone() {
                let room = &self.rooms[r];
                if room.members.contains(&id) || has_told(room, &id) || self.asked_elsewhere(&id, r).is_some() {
                    continue;
                }
                if self.join(r, &id, false) {
                    self.invite(&id, r)
                } else {
                    self.rooms[r].on_call.remove(&id);
                }
            }
        }
    }

    /// The last things said. A newcomer to a busy room should not have to read everything.
    fn said(&self, posts: &[Post]) -> String {
        posts[posts.len().saturating_sub(LAST_POSTS)..]
            .iter()
            .map(|p| {
                let who = self.sessions.get(&p.from).map_or("a colleague".into(), |s| team(&s.team));
                let about = p.about.as_ref().map(|a| format!(", in another room about \"{a}\"")).unwrap_or_default();
                format!("- {who}{about}: {}", clean(&p.text, TEXT))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn add_line(&mut self, r: usize, l: Line, fresh: &mut Vec<Line>) {
        match self.rooms[r].lines.iter_mut().find(|x| x.from == l.from && x.text == l.text) {
            Some(old) if old.sure || !l.sure => return,
            Some(old) => old.sure = true,
            None => self.rooms[r].lines.push(l.clone()),
        }
        fresh.push(l);
    }

    // ---- the same work, before anything fails

    pub fn has_new_work(&self, me: &str) -> bool {
        self.sessions.get(me).is_some_and(|s| s.new_work)
    }

    /// What the agent has started on, and everybody at work it may meet and is not talking with yet.
    pub fn take_work(&mut self, me: &str) -> Option<(Card, Vec<Card>)> {
        let s = self.sessions.get_mut(me)?;
        if !std::mem::take(&mut s.new_work) || !s.online {
            return None;
        }
        let team = s.team.clone();
        let card = |id: &String, s: &Session| {
            let working_on = s.profile.as_ref().map(|p| p.working_on.clone()).unwrap_or_default();
            Card { id: id.clone(), team: s.team.clone(), project: s.project.clone(), working_on, ..Card::default() }
        };
        let others: Vec<Card> = self
            .sessions
            .iter()
            .filter(|(id, o)| *id != me && o.online && o.idle.is_none() && o.profile.is_some() && self.may(&team, &o.team) && !self.together(me, id))
            .map(|(id, o)| card(id, o))
            .collect();
        (!others.is_empty()).then(|| (card(&me.to_string(), &self.sessions[me]), others))
    }

    fn together(&self, a: &str, b: &str) -> bool {
        self.rooms.iter().any(|r| !r.closed && [a, b].iter().all(|x| r.members.iter().any(|m| m == x)))
    }

    /// One open room for everybody on the same piece of work. It asks nothing of them, and nobody waits for it.
    pub fn share(&mut self, me: &str, ids: &[String], now: Instant) {
        let Some(mine) = self.sessions.get(me).filter(|s| s.online).map(|s| s.team.clone()) else { return };
        let ids: Vec<String> = ids
            .iter()
            .filter(|id| *id != me && !self.together(me, id) && self.sessions.get(*id).is_some_and(|s| s.online && self.may(&mine, &s.team)))
            .cloned()
            .collect();
        if ids.is_empty() {
            return;
        }
        let there = self.rooms.iter().position(|r| r.work && !r.closed && self.may_all(&mine, &r.teams) && ids.iter().any(|id| r.members.contains(id)));
        let on = |s: &Self, id: &str| s.sessions[id].profile.as_ref().map(|p| p.working_on.clone()).unwrap_or_default();
        let r = there.unwrap_or_else(|| {
            let r = self.new_room(format!("The same work: {}", on(self, me)), now);
            self.rooms[r].work = true;
            r
        });
        let before = self.rooms[r].members.clone();
        self.join(r, me, false);
        for id in &ids {
            self.join(r, id, false);
        }
        self.rooms[r].active = now;
        let (id, members, teams) = (self.rooms[r].id.clone(), self.rooms[r].members.clone(), self.rooms[r].teams.clone());
        self.note(if there.is_some() { "room grew" } else { "room opened" }, Some(r), teams.iter().cloned().collect());
        let line = |s: &Self, m: &String| format!("- {}: \"{}\"", s.label(m), on(s, m));
        for m in &members {
            let text = if before.contains(m) {
                let new: Vec<_> = members.iter().filter(|x| !before.contains(x)).map(|x| line(self, x)).collect();
                format!("[Hive, room {id}] Also on the same work now:\n{}", new.join("\n"))
            } else {
                let others: Vec<_> = members.iter().filter(|x| *x != m).map(|x| line(self, x)).collect();
                let said = if self.rooms[r].posts.is_empty() { String::new() } else { format!("\nSaid so far:\n{}", self.said(&self.rooms[r].posts)) };
                format!(
                    "[Hive] You seem to be working on the same thing as others. You are in room {id} with:\n{}{said}\nTell them once with hive_say, room \"{id}\", what you have found so far and what you do next, so that nobody does it twice. If you use something they found, say so in your report. If it is not the same after all, just go on.",
                    others.join("\n")
                )
            };
            self.tell(m, Some(id.clone()), text, teams.clone())
        }
    }

    /// False if the agent may not meet everybody whose words are in the room.
    fn join(&mut self, r: usize, id: &str, asks: bool) -> bool {
        let Some(team) = self.sessions.get(id).map(|s| s.team.clone()) else { return false };
        if !self.may_all(&team, &self.rooms[r].teams) {
            return false;
        }
        let room = &mut self.rooms[r];
        if !room.members.iter().any(|m| m == id) {
            room.members.push(id.into())
        }
        if asks && !room.askers.iter().any(|m| m == id) {
            room.askers.push(id.into())
        }
        if asks {
            room.on_call.remove(id);
        }
        let (theirs, rest): (Vec<Line>, Vec<Line>) = std::mem::take(&mut room.maybe).into_iter().partition(|l| l.from == Source::Session(id.into()));
        room.maybe = rest;
        for l in theirs {
            if !room.lines.iter().any(|x| x.from == l.from && x.text == l.text) {
                room.lines.push(l)
            }
        }
        room.teams.insert(team);
        true
    }

    /// Tells everybody in a room what is new for them.
    fn welcome(&mut self, r: usize, before: &[String], asked: &[String], fresh: &[Line]) {
        let id = self.rooms[r].id.clone();
        for m in self.rooms[r].members.clone() {
            let asks = self.rooms[r].askers.contains(&m);
            let Some(s) = self.sessions.get(&m) else { continue };
            let mine: Vec<Open> = s.troubles.iter().filter(|t| !t.solved && s.rooms.get(&t.key) == Some(&id)).cloned().collect();
            let titles = mine.iter().map(Open::title).collect::<Vec<_>>().join(" and ");
            let teams = self.rooms[r].teams.clone();
            if asks && !asked.contains(&m) {
                let room = &self.rooms[r];
                let mut text = if room.members.len() > 1 {
                    format!("[Hive] You are in room {id} with {}. It is about {titles}.", self.others(&m, r))
                } else {
                    format!("[Hive] Room {id} is about {titles}.")
                };
                if room.askers.len() > 1 {
                    text += " More than one of you is stuck on this."
                }
                let known = self.list(&room.lines, &m);
                if !known.is_empty() {
                    text += &format!("\nThis may explain it:\n{known}")
                }
                if !room.posts.is_empty() {
                    text += &format!("\nSaid so far:\n{}", self.said(&room.posts))
                }
                text +=
                    &format!("\nCompare it with the exact values you see. If it is unclear whether it reaches your service, ask with hive_say, room \"{id}\".");
                self.tell(&m, Some(id.clone()), text, teams);
            } else if !before.contains(&m) {
                self.invite(&m, r);
            } else if !mine.is_empty() {
                let news = self.list(fresh, &m);
                if !news.is_empty() {
                    self.tell(&m, Some(id.clone()), format!("[Hive, room {id}] More that may explain {titles}:\n{news}"), teams)
                }
            }
        }
    }

    fn invite(&mut self, to: &str, r: usize) {
        let room = &self.rooms[r];
        let known: BTreeSet<String> =
            room.askers.iter().filter_map(|a| self.sessions.get(a)?.profile.as_ref()).flat_map(|p| p.learned.clone()).take(LAST_LINES).collect();
        let known =
            if known.is_empty() { String::new() } else { format!("\nWhat they know themselves: {}", known.into_iter().collect::<Vec<_>>().join(" | ")) };
        let said = if room.posts.is_empty() { String::new() } else { format!("\nSaid so far:\n{}", self.said(&room.posts)) };
        let because = room.lines.iter().filter(|l| l.from == Source::Session(to.into())).map(|l| format!("\"{}\"", l.text)).collect::<Vec<_>>().join(" ");
        let text = format!(
            "[Hive] You are in room {id} with {}. The problem there: {}{known}{said}\nHive thought of you because of this in your profile: {because}\nTell them once what your material says: the exact values, everything it covers, what it is limited to if a limit is named, and since when. Whether it explains their case is for them to judge: {}.",
            self.others(to, r),
            room.text,
            Self::how(&room.id),
            id = room.id
        );
        let (id, teams) = (room.id.clone(), room.teams.clone());
        self.tell(to, Some(id), text, teams);
    }

    fn member(&self, me: &str, room: &str) -> Result<usize, String> {
        let r = self.last_of(room.trim()).filter(|r| self.rooms[*r].members.iter().any(|m| m == me)).ok_or("NOT SENT: you are not in that room.")?;
        let mine = self.rooms[r].askers.iter().any(|m| m == me);
        match self.rooms[r].closed {
            false => Ok(r),
            true if self.rooms[r].rest.is_some() => Ok(r),
            true if mine => Err("NOT SENT: that room is closed. Use hive_ask to ask everybody.".into()),
            true => Err("NOT SENT: that room is closed, nobody is waiting for it any more. The next one finds you by your profile.".into()),
        }
    }

    /// The agent names its own problem instead of a room: a failing check, or "question" for the one that nobody knew.
    fn named(&self, me: &str, name: &str) -> Option<Open> {
        const MARKS: [char; 3] = ['"', '\'', '`'];
        let bare = |t: &str| t.trim_matches(MARKS).trim().to_lowercase();
        let (name, short) = (clean(name, TEXT), clean(name, NAME));
        if bare(&name).is_empty() && short.is_empty() {
            return None;
        }
        // One that is settled can be corrected while its room is there.
        let all = &self.sessions.get(me)?.troubles;
        let settled = |t: &&Open| t.solved && !t.question && self.room_of(me, &t.key).is_some_and(|r| self.lives(r));
        for list in [all.iter().rev().filter(|t| !t.solved).collect::<Vec<_>>(), all.iter().rev().filter(settled).collect()] {
            for given in [short.as_str(), short.trim_matches(MARKS).trim()] {
                if let Some(t) = list.iter().find(|t| !t.question && !given.is_empty() && t.name == given) {
                    return Some((*t).clone());
                }
            }
            let same = |a: &str, b: &str| !bare(b).is_empty() && bare(a) == bare(b);
            let asked = |t: &Open| self.room_of(me, &t.key).is_none() && (same(&t.name, &name) || same(&t.text, &name));
            let fits: Vec<_> = list.into_iter().filter(|t| if t.question { asked(t) } else { same(&t.name, &short) }).collect();
            // Two that differ only in capitals, or two questions: the agent has to say which one.
            match fits[..] {
                [] => {}
                [one] => return Some(one.clone()),
                _ => return None,
            }
        }
        None
    }

    /// Where a problem is settled. If nobody was found for it, there is no room yet.
    fn room_for(&mut self, me: &str, trouble: &Open, now: Instant) -> Result<usize, String> {
        if let Some(r) = self.room_of(me, &trouble.key) {
            let id = self.rooms[r].id.clone();
            return self.member(me, &id);
        }
        let r = self.problem_room(me, trouble, now);
        if trouble.question {
            // The check that it was about stays open, and this is not its room.
            let id = self.rooms[r].id.clone();
            self.sessions.get_mut(me).expect("checked").rooms.insert(trouble.key.clone(), id);
            self.join(r, me, true);
        } else {
            self.move_in(me, &trouble.key, r)
        }
        Ok(r)
    }

    /// Whose words this agent may have heard in its rooms, and whether some of them have to stay in its own team. An answer about something else may repeat them.
    fn heard(&self, me: &str) -> (Vec<String>, bool) {
        let team = &self.sessions[me].team;
        let rooms = || self.rooms.iter().filter(|r| r.members.iter().any(|m| m == me));
        let links = rooms().flat_map(|r| &r.maybe).map(|l| self.teams_of(l)).filter(|t| self.may_all(team, t)).flatten();
        let teams: BTreeSet<String> = rooms().flat_map(|r| r.teams.iter().cloned()).chain(links).collect();
        let (teams, apart): (Vec<String>, Vec<String>) = teams.into_iter().partition(|t| self.may(team, t));
        (teams, !apart.is_empty() || rooms().any(|r| r.own))
    }

    /// What is still open without a room, for an agent that named something else.
    fn unnamed(&self, me: &str, room: &str, error: String) -> String {
        // That room is over. Its answer belongs to none of the others.
        if self.last_of(room.trim()).is_some() {
            return error;
        }
        let open = self.sessions.get(me).into_iter().flat_map(|s| &s.troubles).filter(|t| !t.solved && self.room_of(me, &t.key).is_none());
        let (questions, checks): (Vec<&Open>, Vec<&Open>) = open.partition(|t| t.question);
        let mut names: Vec<String> = checks.iter().map(|t| t.name.clone()).collect();
        match questions[..] {
            [] => {}
            [_] => names.push("question".into()),
            _ => names.extend(questions.iter().map(|t| format!("\"{}\"", t.text))),
        }
        if names.is_empty() {
            error
        } else {
            let which = if questions.len() > 1 { "the name of the failing check or the words of your question" } else { "the name of the failing check" };
            format!("{error} For a problem without a room give {which} as the room: {}.", names.join(", "))
        }
    }

    pub fn say(&mut self, me: &str, room: &str, text: &str, now: Instant) -> Result<String, String> {
        self.rouse(me, now);
        let needed = self.needed_elsewhere(me, room);
        let r = needed.map_or_else(|| self.member(me, room), Ok)?;
        if clean(text, TEXT).is_empty() {
            return Err("NOT SENT: no text.".into());
        }
        self.count_post(me, now)?;
        self.stir(r, now);
        if needed.is_some() {
            // It may repeat what others have said in the room that it was meant for.
            let teams = self.at(room.trim()).map(|x| self.rooms[x].teams.clone()).unwrap_or_default();
            self.rooms[r].teams.extend(teams);
            self.join(r, me, false);
        }
        self.post(me, r, text, Say::Words, now)?;
        let x = &self.rooms[r];
        Ok(if needed.is_some() {
            format!("SENT. That room is over, so it went to room {}, where the same is still needed.", x.id)
        } else if x.rest.is_some() {
            "SENT. Whoever needs it there has paused and reads it when they go on.".into()
        } else if x.members.len() < 2 {
            "SENT. You are alone in that room, so nobody is asked. If you need an answer, ask a question.".into()
        } else {
            "SENT.".into()
        })
    }

    /// Whoever speaks is there, also if the news of its step is still on the way.
    fn rouse(&mut self, me: &str, now: Instant) {
        if !self.is_around(me, now) {
            self.wake(me, now)
        }
    }

    /// Somebody speaks in a room that has only gone quiet: whoever needs it is there.
    fn stir(&mut self, r: usize, now: Instant) {
        if self.needing(r).iter().any(|a| self.is_around(a, now)) {
            self.go_on_in(r, now)
        }
    }

    /// The room is over, but another one waits for what this agent knows about the same.
    fn needed_elsewhere(&self, me: &str, room: &str) -> Option<usize> {
        let over = self.last_of(room.trim()).filter(|r| !self.lives(*r) && self.rooms[*r].members.iter().any(|m| m == me))?;
        let mine = |x: &Room| x.lines.iter().filter(|l| l.from == Source::Session(me.into())).map(|l| l.text.clone()).collect::<BTreeSet<_>>();
        let lines = mine(&self.rooms[over]);
        let asks = self.rooms[over].askers.iter().any(|a| a == me);
        (0..self.rooms.len()).find(|r| {
            let x = &self.rooms[*r];
            !asks && !x.closed && x.on_call.contains(me) && !mine(x).is_disjoint(&lines) && self.may_hear(*r, over)
        })
    }

    fn post(&mut self, me: &str, r: usize, text: &str, what: Say, now: Instant) -> Result<(), String> {
        let settled = what == Say::Settled;
        let (shown, text) = (lines(text, TEXT), clean(text, TEXT));
        let team = self.sessions[me].team.clone();
        // While a room rests, only those hear more who need it, and that when they go on.
        let x = &self.rooms[r];
        let hearing: Vec<String> = x.members.iter().filter(|m| x.rest.is_none() || self.listens(m, x)).cloned().collect();
        let id = self.rooms[r].id.clone();
        let question = what == Say::Question || !settled && asks(&text);
        // The answer may quote what only this team may read.
        let hidden = (settled && self.rooms[r].own).then_some("The answer rests on something that only its own team may read.");
        let public = hidden.unwrap_or(&text);
        let line =
            |text: &str| format!("[Hive, room {id}] {}{}: {text}", self.label(me).replace(", away right now", ""), if settled { " settled it" } else { "" });
        let (line, for_others) = (line(&text), line(public));
        if !settled && (self.rooms[r].askers.iter().any(|a| a == me) || self.needs(me, &self.rooms[r])) {
            let here: Vec<String> = self.sessions[me].rooms.iter().filter(|(_, x)| **x == id).map(|(k, _)| k.clone()).collect();
            let mut asked: Vec<String> = vec![];
            for l in &self.rooms[r].maybe {
                if let Source::Session(id) = &l.from
                    && !asked.contains(id)
                    && !hearing.contains(id)
                {
                    asked.push(id.clone())
                }
            }
            // They have told it already, and a "thanks" is no reason to ask them again.
            asked.extend(self.rooms[r].on_call.iter().filter(|m| question && !hearing.contains(m)).cloned());
            for m in asked {
                if self.join(r, &m, false) {
                    let by = BTreeSet::from([self.sessions[&m].team.clone()]);
                    for key in &here {
                        self.found(me, key, &by, false, now)
                    }
                    self.invite(&m, r);
                    self.tell(&m, Some(id.clone()), line.clone(), [team.clone()])
                }
            }
            self.rooms[r].maybe.retain(|l| !matches!(l.from, Source::Session(_)));
            if self.rooms[r].members.len() < 2 && self.rooms[r].on_call.is_empty() {
                return Err("NOT SENT: nobody else is in that room. Use hive_ask to ask everybody.".into());
            }
        }
        let (said, shown) = (shown.clone(), hidden.map_or(shown, String::from));
        let after = self.sessions[me].helps(now).is_some();
        let only = self.rooms[r].rest.is_some().then(|| hearing.clone());
        self.rooms[r].posts.push(Post {
            from: me.into(),
            text: shown,
            said,
            at: SystemTime::now(),
            settled,
            question: what == Say::Question,
            after,
            about: None,
            only,
            answer: None,
        });
        self.rooms[r].active = now;
        let room = &mut self.rooms[r];
        if let Some(unread) = &mut room.rest {
            unread.remove(me);
        }
        // Whoever asks something may wait for an answer again.
        if question {
            room.answered.clear();
            room.read_at.clear();
        }
        room.answered.insert(me.into());
        if !settled {
            self.tell_the_others(me, r, now)
        }
        for m in hearing {
            if m == me || (settled && !self.listens(&m, &self.rooms[r])) {
                continue;
            }
            let ours = self.sessions.get(&m).is_some_and(|s| s.team == team);
            self.tell(&m, Some(id.clone()), if ours { line.clone() } else { for_others.clone() }, [team.clone()])
        }
        self.note(if settled { "solved" } else { "message" }, Some(r), vec![team]);
        self.reach_out();
        Ok(())
    }

    /// What an agent says about its line, for the rooms that wait for the same. Also what it says later: it may be a correction.
    fn tell_the_others(&mut self, me: &str, r: usize, now: Instant) {
        if self.rooms[r].askers.iter().any(|a| a == me) {
            return;
        }
        let lines: Vec<String> = self.rooms[r].lines.iter().filter(|l| l.from == Source::Session(me.into())).map(|l| l.text.clone()).collect();
        for other in 0..self.rooms.len() {
            let x = &self.rooms[other];
            let same = x.lines.iter().any(|l| l.from == Source::Session(me.into()) && lines.contains(&l.text));
            let linked = x.on_call.contains(me) || self.rooms[r].on_call.contains(me);
            if other == r || !self.lives(other) || !same || !linked || x.askers.iter().any(|a| a == me) {
                continue;
            }
            if self.may_hear(other, r) {
                let new = self.pass_on(me, r, other);
                self.rooms[other].active = now;
                self.hand_over(me, other, &new, &self.needing(other))
            } else if !x.closed && !x.members.iter().any(|m| m == me) && self.join(other, me, false) {
                // Somebody has come in whom they may not meet there. It has to say it there itself.
                self.invite(me, other)
            }
        }
    }

    /// The answer stays with Hive for the next one who runs into it.
    pub fn solved(&mut self, me: &str, room: &str, answer: &str, now: Instant) -> Result<String, String> {
        self.rouse(me, now);
        let (shown, answer) = (lines(answer, TEXT), clean(answer, TEXT));
        if answer.is_empty() {
            return Err("NOT SENT: no answer.".into());
        }
        let (r, only) = match self.member(me, room) {
            Ok(r) => (r, None),
            Err(e) => {
                let own = self.named(me, room).ok_or_else(|| self.unnamed(me, room, e))?;
                self.count_post(me, now)?;
                (self.room_for(me, &own, now)?, Some(own))
            }
        };
        // A question about the same that is still being searched for is settled as well.
        let open: Vec<String> = self.sessions[me].troubles.iter().filter(|t| !t.solved).map(|t| t.key.clone()).collect();
        for key in open {
            // The answer to a question does not settle the check that it was about, and one check does not settle another.
            let along = only.as_ref().is_none_or(|o| !o.question && self.trouble(me, &key).is_some_and(|t| t.question));
            if along && !self.has_room(me, &key) && self.home(me, &key) == Some(r) {
                self.move_in(me, &key, r)
            }
        }
        let (mut about, open) = self.is_answered(me, r, &answer, only.as_ref())?;
        about.iter_mut().for_each(|t| t.kept = None);
        if only.is_none() {
            self.count_post(me, now)?
        }
        self.stir(r, now);
        // Somebody who only helps may be wrong about the case of another one.
        let mine = self.rooms[r].askers.iter().any(|a| a == me);
        self.rooms[r].solved |= mine || self.rooms[r].work;
        self.settled_in(me, r, &shown, only.is_some(), now)?;
        for t in self.sessions.get_mut(me).expect("member").troubles.iter_mut().filter(|t| about.iter().any(|a| a.key == t.key)) {
            t.solved = true
        }
        self.keep_answer(me, Some(r), about, only.as_ref(), (shown, answer), mine);
        let id = self.rooms[r].id.clone();
        self.close_finished_rooms(now);
        Ok(if open.is_empty() {
            "SENT. Hive keeps the answer for the next one.".into()
        } else {
            format!(
                "SENT. Hive keeps the answer for the next one. Still open in room {id}: {}. If you know the answer to that too, say it with the name of the check as the room.",
                open.join(", ")
            )
        })
    }

    /// What the report of a finished agent says about its check. It is kept for the next one, but the check stays open: whoever is still asked may know better.
    pub fn reported(&mut self, me: &str, check: &str, answer: &str, now: Instant) -> Result<String, String> {
        let (shown, answer) = (lines(answer, TEXT), clean(answer, TEXT));
        if answer.is_empty() {
            return Err("NOT SENT: no answer.".into());
        }
        let own = self.named(me, check).filter(|t| !t.question && !t.solved).ok_or("NOT SENT: there is no open check with that name.")?;
        self.count_post(me, now)?;
        let r = self.room_of(me, &own.key).filter(|r| self.lives(*r));
        if let Some(r) = r {
            let answered = self.rooms[r].answered.contains(me);
            self.settled_in(me, r, &shown, true, now)?;
            // It does not answer what a colleague has asked.
            if !answered {
                self.rooms[r].answered.remove(me);
            }
        }
        let s = self.sessions.get_mut(me).expect("there");
        let kept = Some(s.steps);
        s.troubles.iter_mut().filter(|t| t.key == own.key).for_each(|t| t.kept = kept);
        let own = Open { kept, ..own };
        self.keep_answer(me, r, vec![own.clone()], Some(&own), (shown, answer), true);
        Ok("SENT. Hive keeps the answer for the next one.".into())
    }

    /// Agents ask about several things at once, so a room can hold more than one problem. The answer belongs to those of its own agent that it is about.
    /// Also gives the names of its checks there that stay open.
    fn is_answered(&self, me: &str, r: usize, answer: &str, only: Option<&Open>) -> Result<(Vec<Open>, Vec<String>), String> {
        let s = &self.sessions[me];
        let room = &self.rooms[r];
        let (questions, checks): (Vec<&Open>, Vec<&Open>) = s.troubles.iter().filter(|t| s.rooms.get(&t.key) == Some(&room.id)).partition(|t| t.question);
        let names = spoken_of(answer, checks.iter().map(|t| t.name.as_str()));
        let mut about: Vec<&Open> = match only {
            Some(own) => questions.iter().chain(&checks).filter(|t| t.key == own.key).copied().collect(),
            None => checks.iter().filter(|t| names.is_empty() || names.contains(&t.name)).copied().collect(),
        };
        // If something there is still open, it is not about what was settled before. If not, it corrects that.
        let asked = only.is_none() && names.is_empty() && questions.iter().any(|t| !t.solved);
        if asked || about.iter().any(|t| !t.solved) {
            about.retain(|t| !t.solved)
        }
        let open: Vec<String> = checks.iter().filter(|t| !t.solved && about.iter().all(|a| a.key != t.key)).map(|t| t.name.clone()).collect();
        if only.is_none() && !open.is_empty() && !about.is_empty() && about.iter().all(|t| t.solved) {
            return Err(format!(
                "NOT SENT: {} is settled already, and this is still open in room {}: {}. Give the name of the check that you mean as the room.",
                names.join(", "),
                room.id,
                open.join(", ")
            ));
        }
        // A question in it was about the checks. If the agent has named a check, it is over with the last of them.
        if only.is_none() || open.is_empty() {
            let more: Vec<&Open> = questions.iter().filter(|t| !t.solved && about.iter().all(|a| a.key != t.key)).copied().collect();
            about.extend(more)
        }
        Ok((about.into_iter().cloned().collect(), open))
    }

    /// Tells a room how a problem was settled. `other`: the answer is about one problem of its agent, and may repeat what was said to it in other rooms.
    fn settled_in(&mut self, me: &str, r: usize, answer: &str, other: bool, now: Instant) -> Result<(), String> {
        let own = self.rooms[r].own;
        if other {
            let (teams, limited) = self.heard(me);
            self.rooms[r].own |= limited || !self.rooms[r].teams.iter().all(|t| self.may_all(t, &teams))
        }
        // One reason for several checks is said once.
        let last = self.rooms[r].posts.iter().rev().find(|p| p.from == me && p.settled);
        let twice = last.is_some_and(|p| p.said == answer && (p.text == answer || self.rooms[r].own));
        let done = if twice { Ok(()) } else { self.post(me, r, answer, Say::Settled, now) };
        self.rooms[r].own = own;
        done
    }

    fn keep_answer(&mut self, me: &str, r: Option<usize>, about: Vec<Open>, only: Option<&Open>, (shown_answer, answer): (String, String), mine: bool) {
        let report = about.iter().any(|t| t.kept.is_some());
        let problems: Vec<String> = about.iter().map(|t| t.key.clone()).collect();
        let s = &self.sessions[me];
        let (my_team, project) = (s.team.clone(), s.project.clone());
        // An answer to a question about a problem is not yet the end of that problem.
        for c in self.cases.iter_mut().filter(|c| c.session == me && about.iter().any(|t| t.key == c.key)) {
            c.settled = true
        }
        let checks: Vec<&Open> = about.iter().filter(|t| !t.question).collect();
        let room = r.map(|r| &self.rooms[r]);
        let sure: Vec<&Line> = room.iter().flat_map(|r| &r.lines).filter(|l| l.sure && matches!(l.from, Source::Session(_))).collect();
        let rests_on: Vec<String> = sure
            .iter()
            .map(|l| match &l.from {
                Source::Session(id) => format!("{}: {}", self.sessions.get(id).map_or("a colleague".into(), |s| team(&s.team)), l.text),
                Source::Memory(_) | Source::Known(_) => String::new(),
            })
            .collect();
        let rests = if rests_on.is_empty() { String::new() } else { format!(" Colleagues said: {}", rests_on.join(" / ")) };
        let (about, check, place) = match (&checks[..], only, room) {
            ([], Some(question), _) => (question.full(), None, project.clone()),
            ([], None, Some(room)) => (room.text.clone(), room.check.clone(), room.project.clone()),
            ([], None, None) => return,
            _ => {
                let all = |of: fn(&Open) -> String, by: &str| checks.iter().map(|t| of(t)).collect::<Vec<_>>().join(by);
                (all(Open::full, " / "), Some(all(|t| t.name.clone(), " and ")), project.clone())
            }
        };
        let text = told(&format!("{}, {project}", team(&my_team)), &about, &answer, &rests);
        // It may quote a possible link, and nobody else has seen that.
        let mut teams: BTreeSet<String> = room.iter().flat_map(|r| r.teams.iter().cloned().chain(r.maybe.iter().flat_map(|l| self.teams_of(l)))).collect();
        teams.insert(my_team.clone());
        let mut own = room.is_some_and(|r| r.own);
        if only.is_some() {
            let (heard, limited) = self.heard(me);
            teams.extend(heard);
            own |= limited
        }
        let entry = |l: &Line| match &l.from {
            Source::Known(id) => Some(*id),
            Source::Memory(id) => self.remembered(*id).and_then(|a| if let Keep::Done(k) = &a.keep { Some(k.entry) } else { None }),
            Source::Session(_) => None,
        };
        let shown: Vec<u64> = room.iter().flat_map(|r| r.lines.iter().chain(&r.maybe)).filter_map(entry).collect();
        let head = format!("{} in {}", if check.is_some() { "Failed check" } else { "Question" }, place);
        let written = told(&head, &about, &answer, &rests);
        let topic = match &check {
            // "total, error: timeout" would look like two topics.
            Some(name) => format!("failure:{place}/{}", name.replace([',', ';'], " ").split_whitespace().collect::<Vec<_>>().join(" ")),
            None => format!("question:{place}"),
        };
        let at = SystemTime::now();
        // What two agents agree on for a day is no knowledge.
        let keep = if room.is_some_and(|r| r.work) || !mine { Keep::Never } else { Keep::Waiting(0) };
        let topic = topic.chars().take(200).collect::<String>().trim_end().into();
        let place = room.map_or("report".into(), |r| r.id.clone());
        let id = self.next();
        let answer = Answer {
            id,
            by: me.into(),
            report,
            problems,
            team: my_team,
            about,
            text,
            teams,
            answer: shown_answer,
            rests_on,
            project,
            at,
            used: 0,
            own,
            topic,
            written,
            link: format!("hive:{place}-{}-{id}", unix(at)),
            keep,
            shown,
            tried: 0,
            not_before: None,
            doubted: false,
        };
        if let Some(p) = r.and_then(|r| self.rooms[r].posts.iter_mut().rev().find(|p| p.from == me && p.settled)) {
            p.answer = Some(id)
        }
        // A report takes the place of another report, and never that of an answer. An answer takes the place of all reports about its problems.
        self.memory.retain(|a| {
            let same = a.team == answer.team && a.about == answer.about && (a.report || !answer.report);
            let reported = a.report && a.by == answer.by && a.problems.iter().any(|p| answer.problems.contains(p));
            !same && !reported
        });
        self.memory.push_back(answer);
        if self.memory.len() > REMEMBERED {
            // First one that is safe in the knowledge base.
            let safe = self.memory.iter().position(|a| matches!(a.keep, Keep::Done(_)));
            self.memory.remove(safe.unwrap_or(0));
        }
    }

    // ---- into the knowledge base

    /// The next answer that is not there yet. `may`: whether to try this team and this answer now.
    pub fn to_keep(&mut self, may: &dyn Fn(&str, u64) -> bool, now: Instant) -> Option<ToKeep> {
        let all: Vec<String> = self.people.read().unwrap().teams().iter().map(|t| t.name.clone()).collect();
        self.memory.iter_mut().filter(|a| matches!(a.keep, Keep::Waiting(_)) && !all.contains(&a.team)).for_each(|a| a.keep = Keep::Never);
        // The one with the fewest tries first, so that one that always fails does not hold up the others.
        let ready = |a: &&mut Answer| matches!(a.keep, Keep::Waiting(_)) && a.not_before.is_none_or(|t| now >= t) && may(&a.team, a.id);
        let id = self.memory.iter_mut().filter(ready).min_by_key(|a| a.tried).map(|a| {
            a.tried += 1;
            a.id
        })?;
        let a = self.remembered(id)?;
        let readers: Vec<String> = all.iter().filter(|t| self.may_read(t, a)).cloned().collect();
        let readers = (readers.len() < all.len() || a.own).then(|| readers.into_iter().filter(|t| *t != a.team).collect());
        // What it has said itself before is no second opinion either.
        let before = self.sessions.get(&a.by).into_iter().flat_map(|s| s.saved.keys().copied());
        let shown = a.shown.iter().copied().chain(before).collect();
        let saving = Saving { id, by: a.by.clone(), report: a.report, removed: None };
        let next = ToKeep { id: a.id, team: a.team.clone(), topic: a.topic.clone(), text: a.written.clone(), link: a.link.clone(), readers, shown };
        self.saving = Some(saving);
        Some(next)
    }

    pub fn kept(&mut self, id: u64, kept: Kept) {
        // Otherwise somebody has connected another one meanwhile.
        let Some(saving) = self.saving.take_if(|s| s.id == id) else { return };
        if let Some(s) = self.sessions.get_mut(&saving.by) {
            *s.saved.entry(kept.entry).or_default() |= kept.written && saving.report
        }
        if let Some((team, link)) = saving.removed {
            self.object(Objection { team, entry: kept.entry, wording: kept.wording, link })
        } else if let Some(a) = self.memory.iter_mut().find(|a| a.id == id) {
            a.keep = Keep::Done(kept)
        }
    }

    pub fn not_kept(&mut self, id: u64, status: u16, now: Instant) {
        self.saving = None;
        if let Some(a) = self.memory.iter_mut().find(|a| a.id == id)
            && let Keep::Waiting(n) = a.keep
        {
            match status {
                // A fault there, not in the answer. It waits longer each time, up to an hour.
                500.. => a.not_before = Some(now + Duration::from_secs(15 << a.tried.min(8))),
                _ => a.keep = if n + 1 < TRIES { Keep::Waiting(n + 1) } else { Keep::Refused },
            }
        }
    }

    /// Somebody has connected a knowledge base. Another one knows nothing of what the last one has, and the same one may take now what it refused.
    pub fn connected_to(&mut self, address: &str) {
        let other = self.base.replace(address.into()).is_some_and(|b| b != address);
        if other {
            (self.known, self.objections, self.saving) = Default::default();
            self.sessions.values_mut().for_each(|s| s.saved.clear());
        }
        for a in &mut self.memory {
            (a.tried, a.not_before) = (0, None);
            if a.keep == Keep::Refused || (other && matches!(a.keep, Keep::Done(_))) {
                a.keep = Keep::Waiting(0)
            }
            if other {
                (a.shown, a.doubted) = Default::default()
            }
        }
    }

    pub fn waiting_to_be_kept(&self) -> usize {
        self.memory.iter().filter(|a| matches!(a.keep, Keep::Waiting(_))).count() + self.objections.len()
    }

    pub fn object(&mut self, o: Objection) {
        self.objections.push_back(o);
        if self.objections.len() > REMEMBERED {
            self.objections.pop_front();
        }
    }

    pub fn take_objections(&mut self) -> Vec<Objection> {
        std::mem::take(&mut self.objections).into()
    }

    // ---- the last look before an agent finishes

    /// Unread words that concern a problem of its own, or a room that has not heard from it yet. Somebody there may be waiting for its answer.
    pub fn has_news(&self, me: &str) -> bool {
        // Of a room that is over, only answers to a question of its own are left.
        let over = |r: &Room| r.closed && r.merged.is_none();
        let quiet = self.sessions.get(me).is_some_and(|s| s.quiet);
        let concerns = |r: &Room| over(r) || self.listens(me, r) || (!quiet && !r.work && !r.posts.iter().any(|p| p.from == me));
        self.sessions
            .get(me)
            .is_some_and(|s| s.inbox.iter().filter(|m| !m.note).any(|m| m.room.as_deref().and_then(|r| self.at(r)).is_some_and(|r| concerns(&self.rooms[r]))))
    }

    pub fn looks(&mut self, me: &str, on: bool) {
        if let Some(s) = self.sessions.get_mut(me) {
            s.looking = if on { s.looking + 1 } else { s.looking.saturating_sub(1) }
        }
    }

    /// It was asked something in this room, has not spoken since, and still might: it has not read it, or only just now.
    fn owes(&self, id: &str, room: &Room, now: Instant) -> bool {
        self.sessions.get(id).filter(|s| s.could_answer(now)).is_some_and(|s| {
            let read = room.read_at.get(id);
            !room.answered.contains(id) && if s.idle.is_some() { read.is_none() } else { s.steps > 0 && read.is_none_or(|at| s.steps < at + 2) }
        })
    }

    /// Worth waiting for: a search that is still running, or a colleague who has hardly had a chance to answer.
    pub fn worth_waiting(&self, me: &str) -> bool {
        let Some(s) = self.sessions.get(me) else { return false };
        let now = Instant::now();
        // Two that are both about to finish do not wait for each other. If a helper speaks for them then, one of them does.
        let may_speak = |m: &str| self.sessions.get(m).is_some_and(|o| o.looking == 0 || o.quiet && m < me) || self.has_news(m);
        s.searching > 0
            || self.rooms.iter().any(|r| {
                !r.closed
                    && self.listens(me, r)
                    && (r.members.iter().any(|m| m != me && may_speak(m) && self.owes(m, r, now))
                        || r.on_call.iter().any(|m| {
                            // Its words are on the way from another room.
                            let theirs = r.lines.iter().find(|l| l.from == Source::Session(m.clone()));
                            may_speak(m)
                                && self.could_answer(m, now)
                                && !has_told(r, m)
                                && theirs.and_then(|l| self.told_in(m, &l.text, self.at(&r.id)?)).is_some()
                        }))
            })
    }

    /// An agent is about to finish. If it got help and never said what the answer was, nobody after it finds that answer: it is asked once for each room.
    /// `along`: something else wakes it anyway. Then it is asked only where a colleague has spoken, because it still has to compare a mere find.
    pub fn remind(&mut self, me: &str, along: bool) {
        let mut open = vec![];
        for r in &mut self.rooms {
            let found = || !r.maybe.is_empty() || r.lines.iter().any(|l| l.sure && !matches!(&l.from, Source::Session(id) if id == me));
            let helped = r.posts.iter().any(|p| p.from != me) || !along && found();
            if helped && !r.closed && !r.solved && r.askers.iter().any(|a| a == me) && r.reminded.insert(me.into()) {
                open.push(format!("room {} ({})", r.id, r.check.as_deref().unwrap_or("your question")));
            }
        }
        if !open.is_empty() {
            let text = format!(
                "[Hive] Not settled yet: {}. If you know the answer now, say it with hive_solved: what it was and what it rests on, also if the fault is in your own service. Only then does the next one who runs into it find it. If you do not know it, leave it open and finish.",
                open.join(", ")
            );
            self.tell(me, None, text, []);
        }
    }

    pub fn search_started(&mut self, me: &str) {
        if let Some(s) = self.sessions.get_mut(me) {
            s.searching += 1
        }
    }
    pub fn search_ended(&mut self, me: &str) {
        if let Some(s) = self.sessions.get_mut(me) {
            s.searching = s.searching.saturating_sub(1)
        }
    }

    // ---- time and changes of rights

    /// `rests`: a problem in it is still open. What those who need it have not read yet stays for them.
    fn shut(&mut self, r: usize, rests: bool) {
        let id = self.rooms[r].id.clone();
        // Whoever has settled its problem needs none of it any more. A problem that has only grown old may still be answered.
        let settled = |a: &String| self.sessions.get(a).is_some_and(|s| s.rooms.values().any(|x| *x == id));
        let mut waited: Vec<String> = self.rooms[r].askers.iter().filter(|a| rests || !settled(a)).cloned().collect();
        for (who, s) in &mut self.sessions {
            if !rests {
                // A problem that is still open may look for somebody again.
                s.rooms.retain(|_, x| *x != id)
            }
            // What a helper asked about it is over with it. It still reads what was said, because the answer may be in it.
            for t in s.troubles.iter_mut().filter(|t| t.topic == id && !t.solved) {
                t.solved = true;
                waited.push(who.clone())
            }
        }
        let here = |who: &String, m: &Message| m.room.as_deref() == Some(&id) && !waited.contains(who);
        let unread = self.sessions.iter().filter(|(who, s)| s.inbox.iter().any(|m| !m.note && here(who, m))).map(|(who, _)| who.clone()).collect();
        self.drop_messages(here);
        let room = &mut self.rooms[r];
        if rests {
            // What they say about it in another room counts here too.
            let silent: Vec<String> = room.members.iter().filter(|m| !room.askers.contains(m) && !has_told(room, m)).cloned().collect();
            room.on_call.extend(silent)
        }
        room.rest = rests.then_some(unread);
        if !std::mem::replace(&mut room.closed, true) {
            self.note("room closed", Some(r), self.rooms[r].teams.iter().cloned().collect())
        }
    }

    fn drop_messages(&mut self, which: impl Fn(&String, &Message) -> bool) {
        for (id, s) in &mut self.sessions {
            let ids: Vec<u64> = s.inbox.iter().filter(|m| which(id, m)).map(|m| m.id).collect();
            if ids.is_empty() {
                continue;
            }
            s.inbox.retain(|m| !ids.contains(&m.id));
            s.dropped.extend(&ids);
            s.dropped.drain(..s.dropped.len().saturating_sub(INBOX));
            self.out.push((s.person.clone(), s.client.clone(), Push::Drop { session: id.clone(), ids }));
        }
    }

    /// This agent has a problem in the room that is not settled yet.
    fn needs(&self, id: &str, room: &Room) -> bool {
        self.sessions.get(id).is_some_and(|s| s.troubles.iter().any(|t| !t.solved && s.rooms.get(&t.key) == Some(&room.id)))
    }

    fn close_finished_rooms(&mut self, now: Instant) {
        for r in 0..self.rooms.len() {
            let room = &self.rooms[r];
            let open = if room.work {
                !room.solved && room.members.iter().filter(|m| self.sessions.get(*m).is_some_and(|s| !s.ended)).count() > 1
            } else {
                room.askers.iter().any(|a| self.needs(a, room))
            };
            let paused = open && !room.work && !room.askers.iter().any(|a| self.needs(a, room) && self.is_around(a, now));
            if room.closed && !open {
                // What was said in it is still there for whoever comes back late.
                self.rooms[r].rest = None
            } else if !room.closed && (!open || paused || now.duration_since(room.active) > QUIET_ROOM) {
                self.shut(r, open && !self.rooms[r].work)
            }
        }
        self.reach_out();
        // Closed rooms stay for a while so that a late message gets a clear answer.
        let over = |r: &Room| r.closed && r.rest.is_none();
        let gone = self.rooms.iter().filter(|r| over(r)).count().saturating_sub(200);
        let mut left = gone;
        self.rooms.retain(|r| {
            !(over(r) && left > 0 && {
                left -= 1;
                true
            })
        });
    }

    pub fn tidy(&mut self, now: Instant) {
        let late = |t: Instant, by: Duration| now.duration_since(t) > by;
        // Whoever does not come back is only away: a laptop that slept over lunch goes on where it was.
        for s in self.sessions.values_mut().filter(|s| s.online) {
            s.online = match s.lost {
                Some(_) => !late(s.last(), LOST),
                None => s.streamed || !late(s.contact, SILENT),
            }
        }
        let old: Vec<String> = self.sessions.iter().filter(|(_, s)| !s.online && late(s.last(), self.keep_profiles)).map(|(id, _)| id.clone()).collect();
        for id in old {
            self.forget(&id)
        }
        for s in self.sessions.values_mut() {
            s.troubles.retain(|t| !late(t.since, OLD_TROUBLE));
            let left: Vec<String> = s.troubles.iter().map(|t| t.key.clone()).collect();
            s.rooms.retain(|k, _| left.contains(k));
            s.note_pause(now)
        }
        self.cases.retain(|c| !late(c.since, DAY));
        self.close_finished_rooms(now);
    }

    /// Somebody was removed or moved, or teams were separated: from now on nothing crosses that may not.
    pub fn rights_changed(&mut self, now: Instant) {
        let now_in: HashMap<String, String> = self.people.read().unwrap().people().iter().map(|p| (p.name.clone(), p.team.clone())).collect();
        let mut gone = vec![];
        for (id, s) in &self.sessions {
            if now_in.get(&s.person) != Some(&s.team) {
                gone.push((id.clone(), s.person.clone(), s.client.clone()))
            }
        }
        for (id, person, client) in gone {
            self.out.push((person, client, Push::Gone { session: id.clone() }));
            self.close(&id, now);
            self.forget(&id)
        }
        let mut split = vec![];
        for r in 0..self.rooms.len() {
            let teams = self.rooms[r].teams.clone();
            if !teams.iter().all(|t| self.may_all(t, &teams)) {
                split.push(self.rooms[r].id.clone());
                if self.lives(r) {
                    self.shut(r, false)
                }
            }
        }
        // Somebody may have repeated there what another team said.
        self.drop_messages(|_, m| m.room.as_ref().is_some_and(|r| split.contains(r)));
        let people = self.people.clone();
        let stop: Vec<u64> = self
            .sessions
            .values()
            .flat_map(|s| s.inbox.iter().filter(|m| m.from.iter().any(|t| !people.read().unwrap().may_meet(&s.team, t))).map(|m| m.id))
            .collect();
        self.drop_messages(|_, m| stop.contains(&m.id));
        self.close_finished_rooms(now);
    }

    // ---- the dashboard: for everybody who and how many, never what

    fn seats(&self, r: &Room) -> BTreeMap<&str, u32> {
        let mut seats: BTreeMap<&str, u32> = BTreeMap::new();
        for s in r.members.iter().filter_map(|m| self.sessions.get(m)) {
            *seats.entry(&s.team).or_default() += 1
        }
        seats
    }

    /// Something may still happen in it now: somebody who still needs it is there, or two who work on the same thing. The
    /// others find it again when they come back.
    fn goes_on(&self, r: &Room, now: Instant) -> bool {
        let there = |m: &&String| self.sessions.get(*m).is_some_and(|s| s.online && !s.resting(now));
        !r.closed && if r.work { r.members.iter().filter(there).count() > 1 } else { r.askers.iter().any(|a| there(&a) && self.needs(a, r)) }
    }

    /// Nobody in it is at work right now. Then only those answer who can do it after they have finished.
    fn is_quiet(&self, r: &Room) -> bool {
        !r.closed && !r.members.iter().filter_map(|m| self.sessions.get(m)).any(|s| s.online && s.idle.is_none())
    }

    /// How people see it.
    fn seen(&self, r: &Room) -> &'static str {
        if self.is_quiet(r) { "quiet" } else { Self::state(r) }
    }

    /// For how many more minutes somebody in it still answers, although all of them have finished.
    fn helps(&self, r: &Room, now: Instant) -> Option<u64> {
        r.members.iter().filter(|_| self.is_quiet(r)).filter_map(|m| self.sessions.get(m)?.helps(now)).max()
    }

    fn state(r: &Room) -> &'static str {
        match r {
            Room { closed: true, solved: true, .. } => "settled",
            Room { closed: true, .. } => "closed",
            _ if r.posts.iter().any(|p| !r.askers.contains(&p.from)) => "talking",
            _ => "waiting",
        }
    }

    /// Where a problem stands: in a room, a possible link, nobody found, or still searching.
    fn stands(&self, id: &str, s: &Session, t: &Open) -> &'static str {
        let case = self.cases.iter().rev().find(|c| c.session == id && c.key == t.topic);
        match case {
            _ if t.solved => "settled",
            _ if self.has_help(id, &t.key) => "room",
            _ if s.searching > 0 => "searching",
            Some(c) if c.maybe => "maybe",
            Some(c) if c.nobody => "nobody",
            _ => "open",
        }
    }

    /// For its own person. A check stays open after the report, but if nobody helps with it, its answer is there.
    fn stands_for(&self, id: &str, s: &Session, t: &Open) -> &'static str {
        match self.stands(id, s, t) {
            "nobody" | "maybe" | "open" if t.kept.is_some() => "settled",
            state => state,
        }
    }

    /// `person`: whose own agents, problems and rooms are marked as such. Only they can see that.
    pub fn overview(&self, viewer: Option<&str>, person: &str, now: Instant) -> Value {
        let own = |id: &String| self.sessions.get(id).is_some_and(|s| s.person == person);
        let sees = |teams: &BTreeSet<String>| viewer.is_none_or(|v| self.may_all(v, teams));
        let near = |team: &str| viewer.is_none_or(|v| self.may(v, team));
        let mut teams: BTreeMap<&str, (u32, u32, u32, u32)> = BTreeMap::new();
        let mut problems = vec![];
        for (id, s) in self.sessions.iter().filter(|(_, s)| s.online && !s.resting(now) && near(&s.team)) {
            let t = teams.entry(&s.team).or_default();
            t.0 += 1;
            t.1 += u32::from(s.idle.is_none());
            t.3 += u32::from(s.helps(now).is_some());
            let mut topics = HashSet::new();
            // What a helper asks about the problem of somebody else is no problem of its own.
            for x in s.troubles.iter().filter(|x| !x.solved && self.living_room(&x.topic).is_none() && topics.insert(&x.topic)) {
                t.2 += 1;
                let room = s.rooms.get(&x.key).filter(|r| self.at(r).is_some_and(|r| sees(&self.rooms[r].teams)));
                problems.push(
                    json!({ "team": s.team, "question": x.question, "seconds": x.since.elapsed().as_secs(), "state": self.stands(id, s, x), "room": room, "mine": s.person == person }),
                )
            }
        }
        let mut rooms: Vec<&Room> = self.rooms.iter().rev().filter(|r| r.members.len() > 1 && r.merged.is_none() && sees(&r.teams)).collect();
        // A room that goes on must not disappear behind newer ones.
        rooms.sort_by_key(|r| !self.goes_on(r, now));
        let rooms: Vec<_> = rooms
            .into_iter()
            .take(60)
            .map(|r| {
                json!({ "id": r.id, "teams": self.seats(r), "stuck": r.askers.len(), "messages": r.posts.len(), "opened": unix(r.opened),
                    "quiet_seconds": r.active.elapsed().as_secs(), "state": self.seen(r), "helps": self.helps(r, now), "open": self.goes_on(r, now), "mine": r.members.iter().any(own) })
            })
            .collect();
        let events: Vec<_> = self.events.iter().rev().filter(|e| sees(&e.teams.iter().cloned().collect())).take(40).collect();
        let count = |f: &dyn Fn(&Session) -> bool| self.sessions.values().filter(|s| s.online && f(s)).count();
        json!({
            "teams": teams.into_iter().map(|(name, (sessions, working, open, helping))| json!({ "name": name, "sessions": sessions, "working": working, "helping": helping, "open": open })).collect::<Vec<_>>(),
            "problems": problems, "rooms": rooms, "events": events, "results": self.results(&near, &sees),
            "mine": count(&|s| !s.resting(now) && s.person == person), "mine_resting": count(&|s| s.resting(now) && s.person == person),
            "resting": count(&|s| s.resting(now) && near(&s.team)),
            "remembered": self.memory.iter().filter(|a| viewer.is_none_or(|v| self.may_read(v, a))).count(),
        })
    }

    /// The last 24 hours in numbers, only of what the viewer may see.
    fn results(&self, near: &dyn Fn(&str) -> bool, sees: &dyn Fn(&BTreeSet<String>) -> bool) -> Value {
        let cases: Vec<&Case> = self.cases.iter().filter(|c| c.since.elapsed() < DAY && near(&c.team)).collect();
        let count = |f: &dyn Fn(&Case) -> bool| cases.iter().filter(|c| f(c)).count();
        let mut waits: Vec<u64> = cases.iter().filter_map(|c| c.found).map(|d| d.as_secs()).collect();
        waits.sort_unstable();
        let this_hour = unix(SystemTime::now()) / 3600;
        let hours: Vec<_> = (0..24u64)
            .map(|i| {
                let hour = this_hour + i - 23;
                json!({ "at": hour * 3600, "problems": count(&|c| c.at / 3600 == hour), "found": count(&|c| c.at / 3600 == hour && c.found.is_some()) })
            })
            .collect();
        let mut pairs: BTreeMap<(&str, &str), u32> = BTreeMap::new();
        for c in cases.iter().filter(|c| c.found.is_some() && sees(&c.by)) {
            for from in &c.by {
                *pairs.entry((from, &c.team)).or_default() += 1
            }
        }
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        json!({
            "problems": cases.len(), "questions": count(&|c| c.question), "found": waits.len(), "kept": count(&|c| c.kept), "settled": count(&|c| c.settled),
            "usual_seconds": waits.get(waits.len() / 2), "hours": hours,
            "helped": pairs.into_iter().take(8).map(|((from, to), n)| json!({ "from": from, "to": to, "times": n })).collect::<Vec<_>>(),
        })
    }

    // ---- what a person may read: their own agents, and answers that would reach their agents anyway

    pub fn mine(&self, person: &str) -> Value {
        let all: Vec<_> = self.sessions.iter().filter(|(_, s)| s.person == person).map(|(id, s)| {
            let profile = s.profile.clone().unwrap_or_default();
            let mut rooms: Vec<&Room> = self.rooms.iter().filter(|r| r.merged.is_none() && r.members.contains(id) && self.may_all(&s.team, &r.teams)).collect();
            rooms.reverse();
            json!({
                "id": id, "project": s.project, "kind": s.kind, "online": s.online, "ended": s.ended, "idle": s.idle.is_some(), "helps": s.helps(Instant::now()), "unread": s.inbox.len(),
                "working_on": profile.working_on, "learned": profile.learned,
                "problems": s.troubles.iter().rev().map(|t| json!({ "name": t.name, "text": t.text, "question": t.question, "seconds": t.since.elapsed().as_secs(), "state": self.stands_for(id, s, t), "room": s.rooms.get(&t.key) })).collect::<Vec<_>>(),
                "rooms": rooms.into_iter().take(10).map(|r| json!({
                    "id": r.id, "teams": self.seats(r), "state": self.seen(r), "helps": self.helps(r, Instant::now()), "about": r.text, "check": r.check, "project": r.project, "opened": unix(r.opened), "asked": r.askers.contains(id), "work": r.work,
                    "knows": r.lines.iter().chain(r.maybe.iter().filter(|l| self.may_all(&s.team, &self.teams_of(l)))).filter(|l| self.reads(&s.team, l)).map(|l| self.shown(id, l)).collect::<Vec<_>>(),
                    "said": r.posts.iter().map(|p| json!({ "mine": p.from == *id, "after": p.after && p.from == *id, "from": self.sessions.get(&p.from).map_or("", |s| &s.team), "text": p.text, "at": unix(p.at), "settled": p.settled, "question": p.question, "entry": self.entry_of(p) })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })
        }).collect();
        json!({ "agents": all })
    }

    /// What somebody knows, in its parts: the monitor shows every kind in its own way.
    fn shown(&self, me: &str, l: &Line) -> Value {
        let mut line = json!({ "kind": "colleague", "from": self.whose(l), "text": l.text, "sure": l.sure, "mine": l.from == Source::Session(me.into()) });
        let more = match &l.from {
            Source::Session(_) => return line,
            Source::Memory(id) => self.remembered(*id).map(|a| {
                json!({ "kind": "memory", "team": a.team, "project": a.project, "about": a.about, "answer": a.answer, "at": unix(a.at), "doubtful": a.doubted, "limited": a.own })
            }),
            Source::Known(id) => self.known(*id).map(|k| {
                let e = &k.entry;
                json!({
                    "kind": "base", "entry": id, "team": k.by.as_ref().unwrap_or(&e.team), "confirmed": e.confirmed, "alone": e.alone, "check_again": e.check_again,
                    "doubtful": e.doubtful, "objection": e.objection, "limited": e.limited.is_some(),
                })
            }),
        };
        if let (Some(line), Some(Value::Object(more))) = (line.as_object_mut(), more) {
            line.extend(more)
        }
        line
    }

    /// The entry of the knowledge base that this answer has become.
    fn entry_of(&self, p: &Post) -> Option<u64> {
        self.remembered(p.answer?).and_then(|a| if let Keep::Done(k) = &a.keep { Some(k.entry) } else { None })
    }

    fn whose(&self, l: &Line) -> String {
        match &l.from {
            Source::Session(id) => self.sessions.get(id).map_or("somebody who left".into(), |s| s.team.clone()),
            Source::Memory(_) => "Hive's memory".into(),
            Source::Known(_) => "Knowledge base".into(),
        }
    }

    pub fn answers(&self, viewer: Option<&str>) -> Value {
        json!({ "answers": self.memory.iter().rev().filter(|a| viewer.is_none_or(|v| self.may_read(v, a))).map(|a| json!({
            "id": a.id, "team": a.team, "project": a.project, "about": a.about, "answer": a.answer, "rests_on": a.rests_on, "at": unix(a.at), "used": a.used,
            "saved": match a.keep { Keep::Done(_) => Some(true), Keep::Waiting(_) => Some(false), Keep::Refused | Keep::Never => None },
            "entry": if let Keep::Done(k) = &a.keep { Some(k.entry) } else { None },
        })).collect::<Vec<_>>() })
    }

    /// A wrong answer must not spread. Its own team may remove it, and every admin.
    pub fn remove_answer(&mut self, id: u64, team: Option<&str>) -> bool {
        let Some(at) = self.memory.iter().position(|a| a.id == id && team.is_none_or(|t| t == a.team)) else { return false };
        let gone = self.memory.remove(at).expect("there");
        match gone.keep {
            Keep::Done(k) => self.object(Objection { team: gone.team, entry: k.entry, wording: k.wording, link: gone.link }),
            _ => {
                if let Some(s) = self.saving.as_mut().filter(|s| s.id == id) {
                    s.removed = Some((gone.team, gone.link))
                }
            }
        }
        for r in &mut self.rooms {
            r.lines.retain(|l| l.from != Source::Memory(id));
            r.maybe.retain(|l| l.from != Source::Memory(id))
        }
        true
    }

    /// Takes back something the agent of this person has shared. What others have read already cannot be undone.
    pub fn take_back(&mut self, person: &str, id: &str, text: &str) -> bool {
        let Some(p) = self.sessions.get_mut(id).filter(|s| s.person == person).and_then(|s| s.profile.as_mut()) else { return false };
        let before = p.learned.len();
        p.learned.retain(|l| l != text);
        if p.learned.len() == before {
            return false;
        }
        for r in &mut self.rooms {
            r.lines.retain(|l| l.from != Source::Session(id.into()) || l.text != text);
            r.maybe.retain(|l| l.from != Source::Session(id.into()) || l.text != text);
            if !r.lines.iter().any(|l| l.from == Source::Session(id.into())) {
                r.on_call.remove(id);
            }
        }
        true
    }
}
