//! Who can help whom. The questions to the model are the ones that passed the test runs, see docs/RESEARCH.md.
pub use crate::llm::Turn;
use crate::llm::{Client, Look, Problem};
use futures::future::BoxFuture;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

/// One failing check or question. `key` is short and unique within its agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Trouble {
    pub key: String,
    pub text: String,
}

/// What the model sees of one agent. Answers from earlier rooms look like an agent too.
#[derive(Debug, Clone, Default)]
pub struct Card {
    pub id: String,
    pub team: String,
    pub project: String,
    pub working_on: String,
    pub learned: Vec<String>,
    pub stuck: Vec<Trouble>,
}

#[derive(Debug, Clone)]
pub struct Asker {
    pub id: String,
    pub team: String,
    pub project: String,
    pub learned: Vec<String>,
    pub troubles: Vec<Trouble>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Knows,
    Stuck(String),
}

/// `sure`: the line explains exactly what is seen, or that agent is stuck on the same. Otherwise it is only a hint.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub card: String,
    pub kind: Kind,
    pub text: String,
    pub sure: bool,
}

/// Per agent and problem key.
pub type Hits = HashMap<(String, String), Vec<Hit>>;

/// What a new answer is to those that are known already. The numbers are places in their list.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Says what this one says, in other words.
    Same(usize),
    /// Cannot be true together with these.
    Contradicts(Vec<usize>),
    New,
}

pub trait Search: Send + Sync {
    /// A new answer next to the most similar ones that are known.
    fn compare<'a>(&'a self, _new: &'a str, _known: &'a [String]) -> BoxFuture<'a, Result<Verdict, Problem>> {
        Box::pin(async { Ok(Verdict::New) })
    }

    /// Which of the problems that an agent has open already a new question of it is about. The number is the place in the list.
    fn same_problem<'a>(&'a self, _question: &'a str, _open: &'a [String]) -> BoxFuture<'a, Result<Option<usize>, Problem>> {
        Box::pin(async { Ok(None) })
    }

    /// Every asker against every card, in one question.
    fn fits<'a>(&'a self, askers: &'a [Asker], cards: &'a [Card], look: Look, turn: Turn) -> BoxFuture<'a, Result<Hits, Problem>>;

    /// Who is doing the same piece of work right now, before anything fails. `others` only say what they are working on.
    fn same_work<'a>(&'a self, me: &'a Card, others: &'a [Card]) -> BoxFuture<'a, Result<Vec<String>, Problem>>;

    /// A second look at everybody the first one would invite, side by side and only with the lines in question. Who does not hold up stays as a hint.
    fn judge<'a>(&'a self, me: &'a Asker, cards: &'a [Card], mut hits: Hits) -> BoxFuture<'a, Hits> {
        Box::pin(async move {
            let short: Vec<Card> = cards
                .iter()
                .filter_map(|c| {
                    let mine = || hits.values().flatten().filter(|h| h.sure && h.card == c.id);
                    mine().next()?;
                    let learned = c.learned.iter().filter(|l| mine().any(|h| h.kind == Kind::Knows && h.text == **l)).cloned().collect();
                    let stuck = c.stuck.iter().filter(|t| mine().any(|h| h.kind == Kind::Stuck(t.key.clone()))).cloned().collect();
                    Some(Card { learned, stuck, ..c.clone() })
                })
                .collect();
            if short.is_empty() {
                return hits;
            }
            // If the second look fails, nobody is invited on the word of the quick one: everybody stays as a hint.
            let kept = self.fits(std::slice::from_ref(me), &short, Look::Thorough, Turn::Now).await.unwrap_or_default();
            for (key, list) in &mut hits {
                let ok = kept.get(key);
                for h in list {
                    h.sure = h.sure && ok.is_some_and(|o| o.iter().any(|k| k.sure && k.card == h.card && k.kind == h.kind && k.text == h.text))
                }
            }
            hits
        })
    }
}

/// The first letters of every word: "refund" and "refunds" are one, and so are the parts of "refundStatus".
fn words(text: &str) -> HashSet<String> {
    let mut apart = String::new();
    for c in text.chars() {
        if c.is_uppercase() && apart.ends_with(char::is_lowercase) {
            apart.push(' ')
        }
        apart.extend(c.to_lowercase())
    }
    apart.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).map(|w| w.chars().take(5).collect()).collect()
}

/// Those with rare words in common with one of the problems come first. That decides only the order: everybody is asked about.
/// What the knowledge base has found is always among the first.
pub fn likely_first(asker: &Asker, cards: Vec<Card>) -> Vec<Card> {
    let said: Vec<HashSet<String>> = cards.iter().map(|c| words(&show(c))).collect();
    let mut known_to: HashMap<&str, f64> = HashMap::new();
    for w in said.iter().flatten() {
        *known_to.entry(w).or_default() += 1.0
    }
    let all = cards.len() as f64;
    let problems: Vec<HashSet<String>> = asker.troubles.iter().map(|t| words(&t.text)).collect();
    let fits = |s: &HashSet<String>| {
        let score = |p: &HashSet<String>| p.iter().filter(|w| s.contains(*w)).map(|w| (all / known_to[w.as_str()]).ln() + 0.1).sum::<f64>();
        problems.iter().map(score).fold(0.0, f64::max)
    };
    let mut order: Vec<(f64, Card)> = cards.iter().zip(&said).map(|(c, s)| (if c.id.starts_with('k') { f64::MAX } else { fits(s) }, c.clone())).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    order.into_iter().map(|x| x.1).collect()
}

pub fn team(name: &str) -> String {
    if name.to_lowercase().split_whitespace().any(|w| w == "team") { name.into() } else { format!("{name} team") }
}

fn show(c: &Card) -> String {
    let mut out = format!("[{}] {}: {}", c.id, team(&c.team), if c.working_on.is_empty() { &c.project } else { &c.working_on });
    for (i, l) in c.learned.iter().enumerate() {
        let _ = write!(out, "\n({}.{}) knows: {l}", c.id, i + 1);
    }
    for t in &c.stuck {
        let _ = write!(out, "\n({}.{}) is stuck on: {}", c.id, t.key, t.text);
    }
    out
}

const SYSTEM: &str = "You find the agents who can help with a problem. Your whole reply is one JSON object, nothing before or after it. Inside its texts use no quotation marks.";

/// Settled answers carry the old check with them, and it is easy to take a check that looks the same for an explanation.
const SETTLED: &str = r#"
A line with "Settled:" is an old case. That its check looks the same proves nothing. Take only the answer after "Settled:" and apply it to the values of the new check. It is "exact" only if it then gives just the observed values. If by that answer the new check should have passed, or if it holds for other times, amounts or reasons, it is at most "maybe"."#;

fn question(askers: &[Asker], cards: &[Card]) -> String {
    let settled = if cards.iter().any(|c| c.learned.iter().any(|l| l.contains("Settled: "))) { SETTLED } else { "" };
    let who: Vec<_> = askers
        .iter()
        .map(|a| {
            let troubles: Vec<_> = a.troubles.iter().map(|t| format!("- {}/{}: {}", a.id, t.key, t.text)).collect();
            let known = if a.learned.is_empty() { String::new() } else { format!("\nWhat it knows itself: {}", a.learned.join(" | ")) };
            format!("An agent of the {} ({}) has these failing checks:\n{}{known}", team(&a.team), a.project, troubles.join("\n"))
        })
        .collect();
    let lines: Vec<_> = cards
        .iter()
        .flat_map(|c| (1..=c.learned.len()).map(|i| i.to_string()).chain(c.stuck.iter().map(|t| t.key.clone())).map(move |k| format!("\"{}.{k}\": \"\"", c.id)))
        .collect();
    let fits: Vec<_> =
        askers.iter().flat_map(|a| a.troubles.iter().map(move |t| format!("\"{}/{}\": {{\"exact\": [\"s00.0\"], \"maybe\": []}}", a.id, t.key))).collect();
    format!(
        r#"Agents online now:

{}

----
{}

Which lines explain which check? Suppose the line is true and work out what it would do to this very case, with its times, numbers and order of events.
- "exact": the service would then behave just as observed, down to the value, time or order in the check. Or: that agent is stuck on the same failure of the same thing.
- "maybe": it could reach this service, but the observed values do not follow from it.
- Leave out everything else: a line that is only about a similar subject, or only about the other team's own product.
A line may reach a service through something both depend on: a calendar, a scheduler, a relay, a feed, a rule for all products, an order or a shipment that both handle. Teams use other words for the same thing.{settled}

Reply with only JSON. Fill in EVERY line first, in this order, with at most 10 words: what it would do to these checks if it is true, or "nothing". Then the fits: {{"lines": {{{}}}, "fits": {{{}}}}}, with empty lists where nothing fits."#,
        cards.iter().map(show).collect::<Vec<_>>().join("\n\n"),
        who.join("\n\n"),
        lines.join(", "),
        fits.join(", ")
    )
}

fn read(answer: &Value, askers: &[Asker], cards: &[Card]) -> Hits {
    let find = |reference: &str, me: &str, sure: bool| {
        let (card, line) = reference.trim_matches(|c| "()[] ".contains(c)).split_once('.')?;
        let c = cards.iter().find(|c| c.id == card && c.id != me)?;
        let (kind, text) = match c.stuck.iter().find(|t| t.key == line) {
            Some(t) => (Kind::Stuck(t.key.clone()), t.text.clone()),
            None => (Kind::Knows, c.learned.get(line.parse::<usize>().ok()?.checked_sub(1)?)?.clone()),
        };
        Some(Hit { card: c.id.clone(), kind, text, sure })
    };
    askers
        .iter()
        .flat_map(|a| a.troubles.iter().map(move |t| (a, t)))
        .map(|(a, t)| {
            let fits = &answer["fits"][format!("{}/{}", a.id, t.key)];
            let mut hits: Vec<Hit> = vec![];
            for (list, sure) in [("exact", true), ("maybe", false)] {
                for h in fits[list].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|r| find(r, &a.id, sure)) {
                    if !hits.iter().any(|x| x.card == h.card && x.kind == h.kind && x.text == h.text) {
                        hits.push(h)
                    }
                }
            }
            ((a.id.clone(), t.key.clone()), hits)
        })
        .collect()
}

pub fn work_question(me: &Card, others: &[Card]) -> String {
    let who = |c: &Card| format!("{} ({}): {}", team(&c.team), c.project, c.working_on);
    let others: Vec<_> = others.iter().map(|c| format!("[{}] {}", c.id, who(c))).collect();
    format!(
        r#"Agents at work right now:

{}

----
This agent has just started:
{}

Who of them is doing the same piece of work, so that both would do it twice, or could split it or share what they find? For example the same feature or change, the same suite, the same release check, or the same bug.
Not enough: the same team, the same product, or the same kind of test on something else. When in doubt, leave them out.

Reply with only JSON. First only those who come close, each with at most 12 words on what both of them would do. Then who really is on the same work: {{"close": {{"s00": ""}}, "same": ["s00"]}}, both empty if nobody is."#,
        others.join("\n"),
        who(me)
    )
}

fn read_work(answer: &Value, others: &[Card]) -> Vec<String> {
    let named = answer["same"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|r| r.trim_matches(|c| "()[] ".contains(c)));
    let mut ids: Vec<String> = vec![];
    for id in named.filter(|id| others.iter().any(|c| c.id == *id)) {
        if !ids.iter().any(|x| x == id) {
            ids.push(id.into())
        }
    }
    ids
}

const COMPARE: &str = "You compare what is known. Your whole reply is one JSON object, nothing before or after it. Inside its texts use no quotation marks.";

pub fn compare_question(new: &str, known: &[String]) -> String {
    let known: Vec<_> = known.iter().enumerate().map(|(i, k)| format!("{}. {k}", i + 1)).collect();
    format!(
        r#"A knowledge base keeps what was found out about failed checks and open questions. Somebody wants to save a new answer. Compare it with the most similar ones that are known.

Known:
{}

New: {new}

- "same": a known one says this already, in other words. Nothing that a colleague needs would be lost if the new one is not saved.
- "contradicts": they answer the same thing, and from now on the known one is wrong: a value was changed since, a rule was moved, a bug is fixed. It does not matter that it was right in its time. Whoever reads it now would be misled.
- "new": anything else, also if it is about the same page or the same check. Another reason, another amount or another time is new, as long as the known one still holds today for its own case.

Reply with only JSON, "why" with at most 15 words: {{"answer": {{"why": "", "verdict": "same" | "contradicts" | "new", "numbers": [<the known one that says the same, or every known one it contradicts>]}}}}"#,
        known.join("\n")
    )
}

fn read_verdict(answer: &Value, known: usize) -> Verdict {
    let a = &answer["answer"];
    let number = |n: &Value| n.as_u64().or_else(|| n.as_str()?.trim().parse().ok()).map(|n| n as usize).filter(|n| (1..=known).contains(n));
    let one = |v: &Value| v.as_array().map_or_else(|| number(v).into_iter().collect(), |all| all.iter().filter_map(number).collect::<Vec<_>>());
    let mut at: Vec<usize> = one(&a["numbers"]).into_iter().chain(one(&a["number"])).map(|n| n - 1).collect();
    at.dedup();
    match (a["verdict"].as_str(), at.first()) {
        (Some("same"), Some(first)) => Verdict::Same(*first),
        (Some("contradicts"), Some(_)) => Verdict::Contradicts(at),
        _ => Verdict::New,
    }
}

const SAME: &str =
    "You sort the questions of an agent. Your whole reply is one JSON object, nothing before or after it. Inside its texts use no quotation marks.";

pub fn same_question(question: &str, open: &[String]) -> String {
    let list: Vec<_> = open.iter().enumerate().map(|(i, o)| format!("{}. {o}", i + 1)).collect();
    format!(
        r#"An agent has these problems open, and talks about each of them with colleagues in a room of its own:
{}

Now it asks everybody:
{question}

Does the question belong in one of these rooms?
- It belongs there if it is about the very thing that goes wrong or is unclear there: whoever answers the question also explains that problem. It may use other words, add values that were tried since, or only ask whether one possible reason for it is true.
- It does not belong there if it is about something else on the same service, page or team, or if it tells of a second thing that goes wrong as well: other orders, products or people with a wrong value of their own. The same subject is not enough, and neither is a common reason that you can only guess.
If it asks about several things and one of them is there, it belongs there. When in doubt, it belongs to none.

Reply with only JSON. First, with at most 12 words each: what goes wrong or is unclear in the problem that comes closest, what the question wants to know, and whether that is the same case or a second one. Then the number, from 1 to {} as in the list above, or 0 if it belongs to none: {{"answer": {{"closest": "", "asked": "", "case": "", "number": 0}}}}"#,
        list.join("\n"),
        open.len()
    )
}

fn read_same(answer: &Value, open: usize) -> Option<usize> {
    let n = &answer["answer"]["number"];
    n.as_u64().or_else(|| n.as_str()?.trim().parse().ok()).map(|n| n as usize).filter(|n| (1..=open).contains(n)).map(|n| n - 1)
}

impl Search for Client {
    fn same_problem<'a>(&'a self, question: &'a str, open: &'a [String]) -> BoxFuture<'a, Result<Option<usize>, Problem>> {
        Box::pin(async move {
            let answer = self.ask(SAME, &same_question(question, open), Look::Quick, Turn::Now, "answer").await?;
            Ok(read_same(&answer, open.len()))
        })
    }

    fn compare<'a>(&'a self, new: &'a str, known: &'a [String]) -> BoxFuture<'a, Result<Verdict, Problem>> {
        Box::pin(async move {
            let answer = self.ask(COMPARE, &compare_question(new, known), Look::Thorough, Turn::Later, "answer").await?;
            Ok(read_verdict(&answer, known.len()))
        })
    }

    fn same_work<'a>(&'a self, me: &'a Card, others: &'a [Card]) -> BoxFuture<'a, Result<Vec<String>, Problem>> {
        Box::pin(async move {
            let answer = self.ask(SYSTEM, &work_question(me, others), Look::Quick, Turn::Later, "same").await?;
            Ok(read_work(&answer, others))
        })
    }

    fn fits<'a>(&'a self, askers: &'a [Asker], cards: &'a [Card], look: Look, turn: Turn) -> BoxFuture<'a, Result<Hits, Problem>> {
        Box::pin(async move {
            let answer = self.ask(SYSTEM, &question(askers, cards), look, turn, "fits").await?;
            Ok(read(&answer, askers, cards))
        })
    }
}

/// A small case with a known answer, to see whether a model can do this job at all.
pub async fn trial(client: &Client) -> Result<(), String> {
    let t = |key: &str, text: &str| Trouble { key: key.into(), text: text.into() };
    let me = Asker {
        id: "s1".into(),
        team: "Team A".into(),
        project: "checkout".into(),
        learned: vec!["Orders below 50 euros pay 4.90 euros for shipping.".into()],
        troubles: vec![t("p1", "shipping cost for a basket of 35 euros: expected 4.90, received 0")],
    };
    let card = |id: &str, team: &str, learned: &[&str]| Card {
        id: id.into(),
        team: team.into(),
        project: "shop".into(),
        working_on: "shop tests".into(),
        learned: learned.iter().map(|l| l.to_string()).collect(),
        stuck: vec![],
    };
    let cards = [
        card(
            "s2",
            "Team B",
            &["Since 1 December every order from 30 euros ships for free in all shops, decided by the head of sales.", "The newsletter goes out on Tuesdays."],
        ),
        card("s3", "Team C", &["The search page shows 24 products."]),
    ];
    let hits = client.fits(std::slice::from_ref(&me), &cards, Look::Quick, Turn::Now).await.map_err(|p| p.to_string())?;
    let sure: Vec<_> = hits.values().flatten().filter(|h| h.sure).map(|h| (h.card.as_str(), h.text.contains("30 euros"))).collect();
    if sure == [("s2", true)] {
        Ok(())
    } else {
        Err("The model answers, but it did not find the right colleague in a simple example. Hive would work badly with it. Try a stronger model, or let it think longer.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cards() -> Vec<Card> {
        vec![
            Card { id: "s2".into(), team: "Fares".into(), project: "fares".into(), learned: vec!["first".into(), "second".into()], ..Card::default() },
            Card {
                id: "s3".into(),
                team: "Team C".into(),
                project: "maps".into(),
                stuck: vec![Trouble { key: "p4".into(), text: "same".into() }],
                ..Card::default()
            },
        ]
    }
    fn me() -> Asker {
        Asker {
            id: "s1".into(),
            team: "Trips".into(),
            project: "trips".into(),
            learned: vec!["own".into()],
            troubles: vec![Trouble { key: "p1".into(), text: "limit: expected 50, received 20".into() }],
        }
    }

    #[test]
    fn the_question_names_every_line_and_every_check() {
        let q = question(&[me()], &cards());
        for part in [
            "[s2] Fares team: fares",
            "(s2.2) knows: second",
            "[s3] Team C: maps",
            "(s3.p4) is stuck on: same",
            "- s1/p1: limit: expected 50, received 20",
            "What it knows itself: own",
            r#""s2.1": "", "s2.2": "", "s3.p4": """#,
            r#""s1/p1": {"exact""#,
        ] {
            assert!(q.contains(part), "{part}\n{q}");
        }
    }

    #[test]
    fn the_same_work_is_asked_with_what_everybody_works_on() {
        let on = |c: Card, work: &str| Card { working_on: work.into(), ..c };
        let [first, second] = <[Card; 2]>::try_from(cards()).unwrap();
        let others = [on(first, "regression of the refund flow"), on(second, "map tiles")];
        let q = work_question(&on(Card { id: "s1".into(), team: "Trips".into(), project: "trips".into(), ..Card::default() }, "refund tests"), &others);
        for part in ["[s2] Fares team (fares): regression of the refund flow", "[s3] Team C (maps): map tiles", "Trips team (trips): refund tests"] {
            assert!(q.contains(part), "{part}\n{q}");
        }
        assert_eq!(read_work(&json!({ "same": ["[s2]", "s2", "s1", "s9", 4] }), &others), ["s2"]);
    }

    #[test]
    fn a_settled_answer_is_judged_by_what_it_says() {
        let card =
            |line: &str| Card { id: "k1".into(), team: "K".into(), project: "p".into(), working_on: String::new(), learned: vec![line.into()], stuck: vec![] };
        assert!(question(&[], &[card("Failed check in x: y. Settled: free from 60.")]).contains("is an old case"));
        assert!(!question(&[], &[card("free from 60")]).contains("is an old case"), "otherwise the question stays as it was measured");
    }

    #[test]
    fn only_a_clear_verdict_about_a_known_answer_counts() {
        let q = compare_question("the limit is 60", &["it is 50".into(), "maps".into()]);
        for part in ["1. it is 50\n2. maps", "New: the limit is 60"] {
            assert!(q.contains(part), "{part}\n{q}");
        }
        let read = |v: Value| read_verdict(&json!({ "answer": v }), 2);
        assert_eq!(read(json!({ "verdict": "same", "number": 2 })), Verdict::Same(1));
        assert_eq!(read(json!({ "verdict": "contradicts", "numbers": ["1", 2, 9] })), Verdict::Contradicts(vec![0, 1]));
        assert_eq!(read(json!({ "verdict": "contradicts", "numbers": [] })), Verdict::New);
        for v in [
            json!({ "verdict": "same", "number": 3 }),
            json!({ "verdict": "same", "number": 0 }),
            json!({ "verdict": "new", "number": 1 }),
            json!({}),
            json!("same"),
        ] {
            assert_eq!(read(v), Verdict::New);
        }
    }

    #[test]
    fn a_question_belongs_only_to_a_problem_that_is_there() {
        let q = same_question("Why is it open?", &["lock-20: closed at 20".into(), "maps".into()]);
        for part in ["1. lock-20: closed at 20\n2. maps", "asks everybody:\nWhy is it open?", "from 1 to 2"] {
            assert!(q.contains(part), "{part}\n{q}");
        }
        let read = |v: Value| read_same(&json!({ "answer": { "number": v } }), 2);
        assert_eq!((read(json!(1)), read(json!("2"))), (Some(0), Some(1)));
        for v in [json!(0), json!(3), json!(20), json!(-1), json!(null), json!("none"), json!([1])] {
            assert_eq!(read(v), None);
        }
    }

    #[test]
    fn only_real_lines_count() {
        let hits = read(
            &json!({ "fits": { "s1/p1": { "exact": ["s2.2", "(s3.p4)", "s2.9", "s9.1", "s1.1", "s2.0", "nonsense", 3], "maybe": ["s2.1", "s2.2"] } } }),
            &[me()],
            &cards(),
        );
        let h: Vec<_> = hits[&("s1".to_string(), "p1".to_string())].iter().map(|h| (h.text.as_str(), h.sure, h.kind.clone())).collect();
        assert_eq!(h, [("second", true, Kind::Knows), ("same", true, Kind::Stuck("p4".into())), ("first", false, Kind::Knows)]);
    }
}
