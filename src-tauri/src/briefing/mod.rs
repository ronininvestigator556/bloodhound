//! Briefings: the written comparison of how the Blocs cover one Story.
//!
//! A Briefing is written in small jobs, because the local model is small:
//!
//! 1. A dozen Articles are chosen, spread over the Blocs, and each is read
//!    on its own. The writer notes what it reports as having happened and
//!    what it says somebody claims. Notes belong to one Article, so they
//!    cannot be pinned on the wrong one.
//! 2. The overview is written from the notes of the Articles nearest the
//!    Story's centre, each sentence naming the Articles it rests on.
//! 3. The disputes are found among the claims.
//!
//! Everything a writer returns is checked here: a statement that names no
//! Article that was read is dropped, never shown (see "Briefing rules" in
//! `docs/build-brief.md`). What a Bloc leaves out is not judged: in trials
//! the local model missed facts that were in the text too often, and a wrong
//! "leaves out" is worse than none.
//!
//! The writer is anything that implements [`Writer`]: the local Ollama model
//! today (`ollama`), a paid API later. Perspective is never the writer's to
//! assign (`docs/adr/0001`); it reads Bloc and State-affiliated from the
//! Source list like the rest of the app.

pub mod anthropic;
pub mod ollama;

use crate::grouping::cosine;
use crate::sources::{BLOCS, Source, SourceList, WIRES};
use crate::store::{Store, StoredArticle};
use anyhow::{Result, bail};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::LazyLock;

/// The most Articles a Briefing is written from. Each takes the local model
/// several seconds to read.
pub const MAX_ARTICLES: usize = 12;
/// How many Articles per Bloc are tried for full text before settling for a summary.
const CANDIDATES_PER_BLOC: usize = 3;
/// The writer reads this much of an Article. News puts what matters first.
const TEXT_WORDS: usize = 500;
/// A summary shorter than this says too little to take notes from.
const SUMMARY_MIN_WORDS: usize = 25;
/// The overview is written from the notes of this many Articles.
const OVERVIEW_ARTICLES: usize = 6;
const MAX_POINTS: usize = 6;
const MAX_FIGURES: usize = 12;
const MAX_CITED: usize = 4;
const MAX_CLAIMS: usize = 40;

/// Raised whenever the way Articles are read changes, so notes taken the
/// old way are not reused.
pub const READING_VERSION: u32 = 1;

/// Words that mark a sentence as what somebody says, not what happened.
static SAID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(said|says|say|claimed|claims|alleged|alleges|allegedly|accused|accuses|denied|denies|warned|warns|announced|stated|according to|insisted|insists|vowed|threatened|called for|blamed)\b",
    )
    .unwrap()
});
/// A count, in digits or in words.
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\d|\b(one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|dozens?|hundreds?|thousands?|millions?|billions?)\b",
    )
    .unwrap()
});

const READ: &str = include_str!("read.txt");
const OVERVIEW: &str = include_str!("overview.txt");
const DISPUTES: &str = include_str!("disputes.txt");

/// One piece of work for a writer: instructions, the material to work from,
/// and the JSON shape the answer must have.
#[derive(Debug, Clone)]
pub struct Job {
    pub instructions: &'static str,
    pub material: String,
    pub shape: Value,
}

/// A model that writes Briefings.
pub trait Writer: Sync {
    /// How a Briefing names what wrote it, such as "qwen2.5:7b on this computer".
    fn name(&self) -> String;
    /// Does one job and returns the answer as JSON in the job's shape.
    fn answer(&self, job: &Job) -> impl Future<Output = Result<Value>> + Send;
    /// How many Articles this writer can read side by side. A model on this
    /// computer does one thing at a time.
    fn at_once(&self) -> usize {
        1
    }
}

/// Whether an Article reports something as having happened, or as what
/// somebody says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Event,
    Claim,
}

/// One thing an Article reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub kind: Kind,
    /// For a claim: who makes it. Empty for an event.
    #[serde(default)]
    pub who: String,
    pub text: String,
}

/// A number an Article gives, and who gives it according to the Article.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Figure {
    pub figure: String,
    #[serde(default)]
    pub who: String,
}

/// What the writer noted from one Article.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    #[serde(default)]
    pub points: Vec<Point>,
    #[serde(default)]
    pub figures: Vec<Figure>,
}

/// How much of an Article the writer saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Seen {
    /// The Article's own text, from its page.
    Full,
    /// Only the feed's summary: the page was refused, paywalled or unreadable.
    Summary,
}

impl Seen {
    pub fn as_str(self) -> &'static str {
        match self {
            Seen::Full => "full",
            Seen::Summary => "summary",
        }
    }
}

/// An Article chosen for a Briefing, with what the writer may read of it.
#[derive(Debug, Clone)]
pub struct Chosen {
    pub article: StoredArticle,
    pub seen: Seen,
    /// The start of the full text, or the headline and summary.
    pub text: String,
    /// How near the Article is to the Story's centre.
    pub nearness: f32,
}

/// A Briefing as written and kept. Articles are cited by number: their
/// place in `articles`, counted from 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Briefing {
    pub writer: String,
    pub written_at: i64,
    /// How many Articles the Story had when this was written.
    pub article_count: usize,
    /// False while the disputes are still to come.
    pub finished: bool,
    pub articles: Vec<ReadArticle>,
    pub overview: Vec<Statement>,
    pub disputes: Vec<Dispute>,
    pub figures: Vec<CitedFigure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadArticle {
    pub article_id: i64,
    pub seen: Seen,
    pub points: Vec<Point>,
}

/// One sentence of the overview and the Articles it rests on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Statement {
    pub kind: Kind,
    pub text: String,
    pub articles: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dispute {
    pub question: String,
    pub sides: Vec<Side>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Side {
    pub who: String,
    pub says: String,
    pub articles: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CitedFigure {
    pub figure: String,
    /// Who gives the number according to the Article; empty if the Article gives it itself.
    pub who: String,
    pub article: usize,
}

// --- Choosing what to read --------------------------------------------------

/// A Story's Articles as the Story screen lists them: Wire copy counts
/// once, as the Wire's own Article.
pub fn shown(articles: &[StoredArticle]) -> Vec<&StoredArticle> {
    let in_story: HashSet<i64> = articles.iter().map(|article| article.id).collect();
    articles.iter().filter(|article| article.copy_of.is_none_or(|root| !in_story.contains(&root))).collect()
}

fn bloc_position(source: &Source) -> usize {
    BLOCS.iter().position(|bloc| bloc.id == source.bloc).unwrap_or(BLOCS.len())
}

/// The Articles worth fetching in full: for each Bloc and for the Wires, the
/// few nearest the Story's centre, one per Source. The centre keeps the
/// Briefing on the Story's subject when a Story has drifted. Each comes with
/// its nearness.
pub fn candidates<'a>(articles: &[&'a StoredArticle], sources: &SourceList) -> Vec<(&'a StoredArticle, f32)> {
    let vectors: Vec<&Vec<f32>> = articles.iter().filter_map(|article| article.embedding.as_ref()).collect();
    let centre: Vec<f32> = match vectors.first() {
        Some(first) => {
            (0..first.len()).map(|at| vectors.iter().map(|vector| vector[at]).sum::<f32>() / vectors.len() as f32).collect()
        }
        None => Vec::new(),
    };
    let mut ranked: Vec<(&StoredArticle, f32, usize)> = articles
        .iter()
        .filter_map(|article| {
            let source = sources.get(article.counted_source())?;
            let nearness = article.embedding.as_ref().map_or(0.0, |vector| cosine(vector, &centre));
            Some((*article, nearness, bloc_position(source)))
        })
        .collect();
    // Nearest first within a Bloc; the later Article first among equals.
    ranked.sort_by(|a, b| {
        a.2.cmp(&b.2).then(b.1.total_cmp(&a.1)).then(b.0.published_at.cmp(&a.0.published_at)).then(a.0.id.cmp(&b.0.id))
    });

    let mut taken: HashMap<usize, usize> = HashMap::new();
    let mut sources_taken: HashSet<&str> = HashSet::new();
    let mut found = Vec::new();
    for (article, nearness, position) in ranked {
        let count = taken.entry(position).or_default();
        if *count < CANDIDATES_PER_BLOC && sources_taken.insert(article.counted_source()) {
            *count += 1;
            found.push((article, nearness));
        }
    }
    found
}

fn first_words(text: &str, max: usize) -> String {
    text.split_whitespace().take(max).collect::<Vec<_>>().join(" ")
}

/// Settles which candidates are read. `texts` holds the full text of those
/// whose page could be read. Every Bloc gets one Article first, in full if
/// any of its candidates could be, else from a summary that says enough;
/// then more full Articles are added, Bloc by Bloc, up to [`MAX_ARTICLES`].
/// The result is in Bloc order, Wires last: the order Articles are numbered in.
pub fn choose(
    candidates: &[(&StoredArticle, f32)],
    texts: &HashMap<i64, String>,
    sources: &SourceList,
) -> Vec<Chosen> {
    let position = |article: &StoredArticle| sources.get(article.counted_source()).map_or(BLOCS.len(), bloc_position);
    let full = |article: &StoredArticle| texts.get(&article.id).map(|text| first_words(text, TEXT_WORDS));
    let summary = |article: &StoredArticle| {
        let text = if article.summary.is_empty() {
            article.headline.clone()
        } else {
            format!("{}. {}", article.headline, article.summary)
        };
        (text.split_whitespace().count() >= SUMMARY_MIN_WORDS).then_some(text)
    };
    let pick = |(article, nearness): &(&StoredArticle, f32), seen: Seen, text: String| Chosen {
        article: (*article).clone(),
        seen,
        text,
        nearness: *nearness,
    };

    let mut chosen: Vec<Chosen> = Vec::new();
    let mut picked: HashSet<i64> = HashSet::new();
    let mut positions: Vec<usize> = candidates.iter().map(|(article, _)| position(article)).collect();
    positions.dedup();

    // One Article for every Bloc.
    for &at in &positions {
        let of_bloc = || candidates.iter().filter(|(article, _)| position(article) == at);
        let found = of_bloc()
            .find_map(|candidate| Some(pick(candidate, Seen::Full, full(candidate.0)?)))
            .or_else(|| of_bloc().find_map(|candidate| Some(pick(candidate, Seen::Summary, summary(candidate.0)?))));
        if let Some(found) = found {
            picked.insert(found.article.id);
            chosen.push(found);
        }
    }
    // Then more, read in full, a Bloc at a time.
    for _ in 1..CANDIDATES_PER_BLOC {
        for &at in &positions {
            if chosen.len() >= MAX_ARTICLES {
                break;
            }
            let next = candidates
                .iter()
                .filter(|(article, _)| position(article) == at && !picked.contains(&article.id))
                .find_map(|candidate| Some(pick(candidate, Seen::Full, full(candidate.0)?)));
            if let Some(next) = next {
                picked.insert(next.article.id);
                chosen.push(next);
            }
        }
    }
    chosen.truncate(MAX_ARTICLES);
    chosen.sort_by_key(|chosen| position(&chosen.article));
    chosen
}

// --- The jobs ---------------------------------------------------------------

fn numbers() -> Value {
    json!({ "type": "array", "items": { "type": "integer" }, "minItems": 1, "maxItems": MAX_CITED })
}

fn kind_shape() -> Value {
    json!({ "type": "string", "enum": ["event", "claim"] })
}

fn read_job(chosen: &Chosen, source: &Source) -> Job {
    let text = match chosen.seen {
        Seen::Full => chosen.text.clone(),
        Seen::Summary => format!("(Only this summary of the Article is available.)\n{}", chosen.text),
    };
    Job {
        instructions: READ,
        material: format!(
            "Source: {} ({})\nHeadline: {}\n\n{}",
            source.name, source.country, chosen.article.headline, text
        ),
        shape: json!({
            "type": "object",
            "required": ["points", "figures"],
            "properties": {
                "points": { "type": "array", "minItems": 1, "maxItems": MAX_POINTS, "items": {
                    "type": "object",
                    "required": ["kind", "who", "text"],
                    "properties": { "kind": kind_shape(), "who": { "type": "string" }, "text": { "type": "string" } },
                }},
                "figures": { "type": "array", "maxItems": 4, "items": {
                    "type": "object",
                    "required": ["figure", "who"],
                    "properties": { "figure": { "type": "string" }, "who": { "type": "string" } },
                }},
            },
        }),
    }
}

/// Tidies what the writer noted from one Article. A figure has to hold a
/// number and be a phrase, not a sentence copied from the points.
fn notes_from(answer: Value) -> Result<Notes> {
    let mut notes: Notes = serde_json::from_value(answer)?;
    for point in &mut notes.points {
        point.text = point.text.trim().to_string();
        // The small model often marks "the navy said five ships burned" as
        // an event. Whatever rests on somebody's word is a claim.
        if SAID.is_match(&point.text) {
            point.kind = Kind::Claim;
        }
        point.who = if point.kind == Kind::Claim { point.who.trim().to_string() } else { String::new() };
    }
    notes.points.retain(|point| !point.text.is_empty());
    notes.points.truncate(MAX_POINTS);
    for figure in &mut notes.figures {
        figure.figure = figure.figure.trim().to_string();
        figure.who = figure.who.trim().to_string();
    }
    let points: HashSet<&str> = notes.points.iter().map(|point| point.text.as_str()).collect();
    notes.figures.retain(|figure| {
        NUMBER.is_match(&figure.figure)
            && figure.figure.chars().count() <= 140
            && !points.contains(figure.figure.as_str())
    });
    Ok(notes)
}

fn label(source: &Source) -> String {
    let bloc = if source.is_wire() {
        "a Wire".to_string()
    } else {
        BLOCS.iter().find(|bloc| bloc.id == source.bloc).map_or(source.bloc.clone(), |bloc| format!("{} Bloc", bloc.name))
    };
    let state = if source.state_affiliated { ", State-affiliated" } else { "" };
    format!("{}, {bloc}{state}", source.name)
}

fn overview_job(read: &[(Chosen, Notes)], sources: &SourceList) -> Job {
    // The Wires first, then the Articles nearest the Story's centre, those read in full before summaries.
    let mut order: Vec<usize> = (0..read.len()).collect();
    order.sort_by(|&a, &b| {
        let rank = |at: usize| {
            let chosen = &read[at].0;
            let wire = sources.is_wire(chosen.article.counted_source()) && chosen.seen == Seen::Full;
            (!wire, chosen.seen != Seen::Full)
        };
        rank(a).cmp(&rank(b)).then(read[b].0.nearness.total_cmp(&read[a].0.nearness))
    });
    let mut central: Vec<usize> = order.into_iter().take(OVERVIEW_ARTICLES).collect();
    central.sort();

    let mut lines = Vec::new();
    for at in central {
        let (chosen, notes) = &read[at];
        let Some(source) = sources.get(chosen.article.counted_source()) else { continue };
        for point in &notes.points {
            let mark = match (point.kind, point.who.is_empty()) {
                (Kind::Event, _) => "reported as having happened".to_string(),
                (Kind::Claim, true) => "a claim".to_string(),
                (Kind::Claim, false) => format!("a claim by {}", point.who),
            };
            lines.push(format!("[{}] {} ({mark}): {}", at + 1, label(source), point.text));
        }
    }
    Job {
        instructions: OVERVIEW,
        material: lines.join("\n"),
        shape: json!({
            "type": "object",
            "required": ["sentences"],
            "properties": { "sentences": { "type": "array", "minItems": 3, "maxItems": 9, "items": {
                "type": "object",
                "required": ["kind", "text", "articles"],
                "properties": { "kind": kind_shape(), "text": { "type": "string" }, "articles": numbers() },
            }}},
        }),
    }
}

/// Keeps the numbers that name an Article that was read, each once.
fn cited(numbers: &[i64], count: usize) -> Vec<usize> {
    let mut kept: Vec<usize> = Vec::new();
    for &number in numbers {
        if number >= 1 && number as usize <= count && !kept.contains(&(number as usize)) {
            kept.push(number as usize);
        }
    }
    kept.sort();
    kept
}

#[derive(Deserialize)]
struct WrittenStatement {
    kind: Kind,
    text: String,
    #[serde(default)]
    articles: Vec<i64>,
}

#[derive(Deserialize)]
struct WrittenOverview {
    #[serde(default)]
    sentences: Vec<WrittenStatement>,
}

/// The overview as written, without any sentence that rests on no Article.
fn overview_from(answer: Value, count: usize) -> Result<Vec<Statement>> {
    let written: WrittenOverview = serde_json::from_value(answer)?;
    Ok(written
        .sentences
        .into_iter()
        .map(|sentence| Statement {
            kind: if SAID.is_match(&sentence.text) { Kind::Claim } else { sentence.kind },
            text: sentence.text.trim().to_string(),
            articles: cited(&sentence.articles, count),
        })
        .filter(|statement| !statement.text.is_empty() && !statement.articles.is_empty())
        .collect())
}

/// The job of finding disputes, or `None` when there are too few claims for
/// two parties to be at odds.
fn disputes_job(read: &[(Chosen, Notes)]) -> Option<Job> {
    let mut lines = Vec::new();
    let mut articles_with_claims = 0;
    for (at, (_, notes)) in read.iter().enumerate() {
        let claims: Vec<&Point> = notes.points.iter().filter(|point| point.kind == Kind::Claim).collect();
        articles_with_claims += usize::from(!claims.is_empty());
        for claim in claims {
            let who = if claim.who.is_empty() { "unnamed" } else { &claim.who };
            lines.push(format!("[{}] {who}: {}", at + 1, claim.text));
        }
    }
    if articles_with_claims < 2 {
        return None;
    }
    lines.truncate(MAX_CLAIMS);
    let side = json!({
        "type": "object",
        "required": ["who", "says", "articles"],
        "properties": { "who": { "type": "string" }, "says": { "type": "string" }, "articles": numbers() },
    });
    Some(Job {
        instructions: DISPUTES,
        material: lines.join("\n"),
        shape: json!({
            "type": "object",
            "required": ["disputes"],
            "properties": { "disputes": { "type": "array", "maxItems": 3, "items": {
                "type": "object",
                "required": ["question", "sides"],
                "properties": {
                    "question": { "type": "string" },
                    "sides": { "type": "array", "minItems": 2, "maxItems": 3, "items": side },
                },
            }}},
        }),
    })
}

#[derive(Deserialize)]
struct WrittenSide {
    #[serde(default)]
    who: String,
    #[serde(default)]
    says: String,
    #[serde(default)]
    articles: Vec<i64>,
}

#[derive(Deserialize)]
struct WrittenDispute {
    #[serde(default)]
    question: String,
    #[serde(default)]
    sides: Vec<WrittenSide>,
}

#[derive(Deserialize)]
struct WrittenDisputes {
    #[serde(default)]
    disputes: Vec<WrittenDispute>,
}

/// The disputes as written, keeping those with at least two sides that each
/// rest on an Article, and each dispute once however the sides are ordered.
fn disputes_from(answer: Value, count: usize) -> Result<Vec<Dispute>> {
    let written: WrittenDisputes = serde_json::from_value(answer)?;
    let mut seen: HashSet<Vec<String>> = HashSet::new();
    let mut said_before: HashSet<String> = HashSet::new();
    let mut disputes = Vec::new();
    for dispute in written.disputes {
        let sides: Vec<Side> = dispute
            .sides
            .into_iter()
            .map(|side| Side {
                who: side.who.trim().to_string(),
                says: side.says.trim().to_string(),
                articles: cited(&side.articles, count),
            })
            .filter(|side| !side.who.is_empty() && !side.says.is_empty() && !side.articles.is_empty())
            .collect();
        let mut said: Vec<String> = sides.iter().map(|side| side.says.to_lowercase()).collect();
        said.sort();
        said.dedup();
        // Sides that say the same thing are not at odds, and a side brought
        // back from an earlier dispute is the writer filling space.
        let reused = said.iter().any(|says| said_before.contains(says));
        if said.len() < 2 || dispute.question.trim().is_empty() || reused || !seen.insert(said.clone()) {
            continue;
        }
        said_before.extend(said);
        disputes.push(Dispute { question: dispute.question.trim().to_string(), sides });
    }
    Ok(disputes)
}

/// Every number the Articles give, each with who gives it and the Article it is from.
fn figures(read: &[(Chosen, Notes)]) -> Vec<CitedFigure> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut found = Vec::new();
    for (at, (_, notes)) in read.iter().enumerate() {
        for figure in &notes.figures {
            if seen.insert(figure.figure.to_lowercase()) {
                found.push(CitedFigure { figure: figure.figure.clone(), who: figure.who.clone(), article: at + 1 });
            }
        }
    }
    found.truncate(MAX_FIGURES);
    found
}

// --- Writing ----------------------------------------------------------------

/// What `write` tells its caller as it goes.
#[derive(Debug)]
pub enum Step<'a> {
    /// About to read Article `number` of `total`.
    Reading { number: usize, total: usize },
    /// Notes were taken from an Article; worth keeping so it is not read twice.
    Read { article_id: i64, seen: Seen, notes: &'a Notes },
    WritingOverview,
    /// The Briefing so far: everything but the disputes.
    Draft(&'a Briefing),
    FindingDisputes,
}

/// Writes a Briefing from the chosen Articles. `known` holds notes already
/// taken from some of them by this writer. `on` hears each step and answers
/// whether to go on; when it says no, nothing is returned.
pub async fn write<W: Writer>(
    writer: &W,
    chosen: Vec<Chosen>,
    known: &HashMap<i64, Notes>,
    article_count: usize,
    sources: &SourceList,
    clock: &(dyn Fn() -> i64 + Sync),
    on: &(dyn Fn(Step<'_>) -> bool + Sync),
) -> Result<Option<Briefing>> {
    if chosen.is_empty() {
        bail!("none of this Story's Articles could be read, in full or as a summary");
    }
    let total = chosen.len();
    if !on(Step::Reading { number: 1, total }) {
        return Ok(None);
    }
    // Read in the order chosen, several at a time if the writer can.
    let mut reading = futures::stream::iter(chosen.into_iter().map(|chosen| async move {
        if let Some(notes) = known.get(&chosen.article.id) {
            return Ok(Some((chosen, notes.clone())));
        }
        let Some(source) = sources.get(chosen.article.counted_source()) else { return Ok(None) };
        let notes = notes_from(writer.answer(&read_job(&chosen, source)).await?)?;
        on(Step::Read { article_id: chosen.article.id, seen: chosen.seen, notes: &notes });
        anyhow::Ok(Some((chosen, notes)))
    }))
    .buffered(writer.at_once().max(1));
    let mut read: Vec<(Chosen, Notes)> = Vec::with_capacity(total);
    let mut done = 0;
    while let Some(outcome) = reading.next().await {
        read.extend(outcome?);
        done += 1;
        if done < total && !on(Step::Reading { number: done + 1, total }) {
            return Ok(None);
        }
    }
    drop(reading);

    if !on(Step::WritingOverview) {
        return Ok(None);
    }
    let overview = overview_from(writer.answer(&overview_job(&read, sources)).await?, read.len())?;
    let mut briefing = Briefing {
        writer: writer.name(),
        written_at: clock(),
        article_count,
        finished: false,
        articles: read
            .iter()
            .map(|(chosen, notes)| ReadArticle {
                article_id: chosen.article.id,
                seen: chosen.seen,
                points: notes.points.clone(),
            })
            .collect(),
        overview,
        disputes: Vec::new(),
        figures: figures(&read),
    };
    if !on(Step::Draft(&briefing)) {
        return Ok(None);
    }

    if let Some(job) = disputes_job(&read) {
        if !on(Step::FindingDisputes) {
            return Ok(None);
        }
        briefing.disputes = disputes_from(writer.answer(&job).await?, read.len())?;
    }
    briefing.written_at = clock();
    briefing.finished = true;
    Ok(Some(briefing))
}

// --- What the interface draws ----------------------------------------------

/// An Article a Briefing was written from, as the Story screen names it.
#[derive(Debug, Serialize)]
pub struct ReadView {
    /// The number the Briefing cites it by.
    pub number: usize,
    pub source_name: String,
    /// A Bloc id, or "wires".
    pub bloc_id: String,
    pub state_affiliated: bool,
    pub headline: String,
    pub url: String,
    pub seen: Seen,
    pub points: Vec<Point>,
}

#[derive(Debug, Serialize)]
pub struct BriefingView {
    pub writer: String,
    pub written_at: i64,
    pub finished: bool,
    /// How many Articles the Story had when the Briefing was written.
    pub article_count: usize,
    /// How many Articles have joined the Story since.
    pub arrived_since: usize,
    pub articles: Vec<ReadView>,
    pub overview: Vec<Statement>,
    pub disputes: Vec<Dispute>,
    pub figures: Vec<CitedFigure>,
}

/// A Briefing with its Articles named, ready to draw. `articles_now` is how
/// many Articles the Story has today.
pub fn view(briefing: Briefing, articles_now: usize, store: &Store, sources: &SourceList) -> Result<BriefingView> {
    let mut articles = Vec::with_capacity(briefing.articles.len());
    for (at, read) in briefing.articles.into_iter().enumerate() {
        let article = store.article(read.article_id)?;
        let source = article.as_ref().and_then(|article| sources.get(article.counted_source()));
        articles.push(ReadView {
            number: at + 1,
            source_name: source.map_or("A Source no longer in the list".to_string(), |source| source.name.clone()),
            bloc_id: source.map_or(String::new(), |source| {
                if source.is_wire() { WIRES.to_string() } else { source.bloc.clone() }
            }),
            state_affiliated: source.is_some_and(|source| source.state_affiliated),
            headline: article.as_ref().map(|article| article.headline.clone()).unwrap_or_default(),
            url: article.map(|article| article.url).unwrap_or_default(),
            seen: read.seen,
            points: read.points,
        });
    }
    Ok(BriefingView {
        writer: briefing.writer,
        written_at: briefing.written_at,
        finished: briefing.finished,
        article_count: briefing.article_count,
        arrived_since: articles_now.saturating_sub(briefing.article_count),
        articles,
        overview: briefing.overview,
        disputes: briefing.disputes,
        figures: briefing.figures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const SOURCES: &str = r#"
        [[source]]
        id = "reuters"
        name = "Reuters"
        country = "United Kingdom"
        funder = "Thomson Reuters"
        bloc = "wires"
        state_affiliated = false
        credits = ["Reuters"]

        [[source]]
        id = "nyt"
        name = "New York Times"
        country = "United States"
        funder = "New York Times Company"
        bloc = "united-states"
        state_affiliated = false
        feeds = ["https://example.com/feed"]

        [[source]]
        id = "wsj"
        name = "The Wall Street Journal"
        country = "United States"
        funder = "News Corp"
        bloc = "united-states"
        state_affiliated = false
        feeds = ["https://example.com/feed"]

        [[source]]
        id = "tass"
        name = "TASS"
        country = "Russia"
        funder = "Russian government"
        bloc = "russia"
        state_affiliated = true
        feeds = ["https://example.com/feed"]
    "#;

    fn sources() -> SourceList {
        SourceList::parse(SOURCES).unwrap()
    }

    fn article(id: i64, source_id: &str, summary: &str, vector: [f32; 2]) -> StoredArticle {
        StoredArticle {
            id,
            source_id: source_id.to_string(),
            url: format!("https://example.com/{id}"),
            headline: format!("Headline {id}"),
            summary: summary.to_string(),
            byline: None,
            published_at: 1000 + id,
            fetched_at: 1000 + id,
            wire_id: None,
            copy_of: None,
            story_id: Some(1),
            embedding: Some(vector.to_vec()),
        }
    }

    const LONG: &str = "The port reopened on Monday after dock workers ended a strike that had halted grain shipments \
                        for nine days, the harbour authority said in a statement to reporters at the gate.";

    /// Answers each kind of job from a fixed script and remembers what it was asked.
    struct Scripted {
        overview: Value,
        disputes: Value,
        asked: Mutex<Vec<String>>,
    }

    impl Scripted {
        fn new(overview: Value, disputes: Value) -> Self {
            Self { overview, disputes, asked: Mutex::new(Vec::new()) }
        }
    }

    impl Writer for Scripted {
        fn name(&self) -> String {
            "a scripted writer".to_string()
        }

        async fn answer(&self, job: &Job) -> Result<Value> {
            self.asked.lock().unwrap().push(job.material.clone());
            Ok(if job.instructions == READ {
                let source = job.material.lines().next().unwrap_or_default().to_string();
                json!({
                    "points": [
                        { "kind": "event", "who": "", "text": format!("The port reopened. {source}") },
                        { "kind": "claim", "who": "The union", "text": format!("The union said it won. {source}") },
                    ],
                    "figures": [
                        { "figure": "9 days of halted shipments", "who": "the harbour authority" },
                        { "figure": "a long time", "who": "" },
                        { "figure": "Three ships waiting", "who": "" },
                    ],
                })
            } else if job.instructions == OVERVIEW {
                self.overview.clone()
            } else {
                self.disputes.clone()
            })
        }
    }

    fn chosen(articles: &[StoredArticle], texts: &[(i64, &str)]) -> Vec<Chosen> {
        let sources = sources();
        let shown = shown(articles);
        let texts: HashMap<i64, String> = texts.iter().map(|(id, text)| (*id, text.to_string())).collect();
        choose(&candidates(&shown, &sources), &texts, &sources)
    }

    async fn written(writer: &Scripted, chosen: Vec<Chosen>, known: &HashMap<i64, Notes>) -> Briefing {
        write(writer, chosen, known, 7, &sources(), &|| 5000, &|_| true).await.unwrap().unwrap()
    }

    #[test]
    fn each_bloc_gets_the_article_nearest_the_storys_centre() {
        let articles = [
            article(1, "nyt", LONG, [1.0, 0.0]),
            article(2, "nyt", LONG, [0.9, 0.1]),
            article(3, "wsj", LONG, [0.0, 1.0]),
            article(4, "tass", LONG, [1.0, 0.1]),
        ];
        let texts = [(1, LONG), (2, LONG), (3, LONG), (4, LONG)];
        let chosen = chosen(&articles, &texts);
        // One per Source: the New York Times Article nearer the centre, not both.
        let ids: Vec<i64> = chosen.iter().map(|chosen| chosen.article.id).collect();
        assert_eq!(ids, [2, 3, 4]);
    }

    #[test]
    fn full_text_is_preferred_and_a_thin_summary_is_not_read() {
        let articles = [
            article(1, "nyt", "", [1.0, 0.0]),
            article(2, "wsj", LONG, [0.6, 0.4]),
            article(3, "tass", LONG, [1.0, 0.0]),
            article(4, "reuters", "", [1.0, 0.0]),
        ];
        let chosen = chosen(&articles, &[(2, LONG)]);
        let read: Vec<(i64, Seen)> = chosen.iter().map(|chosen| (chosen.article.id, chosen.seen)).collect();
        // The Wall Street Journal stands for its Bloc because its page could be read,
        // TASS is read from its summary, and Reuters, with a headline alone, is left out.
        assert_eq!(read, [(2, Seen::Full), (3, Seen::Summary)]);
    }

    #[test]
    fn wire_copy_counts_once() {
        let mut copy = article(2, "nyt", LONG, [1.0, 0.0]);
        copy.wire_id = Some("reuters".to_string());
        copy.copy_of = Some(1);
        let articles = [article(1, "reuters", LONG, [1.0, 0.0]), copy];
        assert_eq!(shown(&articles).len(), 1);
    }

    #[tokio::test]
    async fn a_statement_that_names_no_article_that_was_read_is_dropped() {
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let writer = Scripted::new(
            json!({ "sentences": [
                { "kind": "event", "text": "The port reopened.", "articles": [1, 2, 2] },
                { "kind": "claim", "text": "The union said it won.", "articles": [9] },
                { "kind": "event", "text": "Ships are moving.", "articles": [] },
                { "kind": "event", "text": "Grain left the port.", "articles": [2, 7] },
            ]}),
            json!({ "disputes": [] }),
        );
        let briefing = written(&writer, chosen(&articles, &[(1, LONG), (2, LONG)]), &HashMap::new()).await;
        let overview: Vec<(&str, &[usize])> =
            briefing.overview.iter().map(|statement| (statement.text.as_str(), statement.articles.as_slice())).collect();
        assert_eq!(overview, [("The port reopened.", &[1, 2][..]), ("Grain left the port.", &[2][..])]);
        assert!(briefing.finished);
        assert_eq!(briefing.article_count, 7);
    }

    #[tokio::test]
    async fn a_dispute_needs_two_sides_that_differ_and_is_given_once() {
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let side = |who: &str, says: &str, articles: Value| json!({ "who": who, "says": says, "articles": articles });
        let writer = Scripted::new(
            json!({ "sentences": [{ "kind": "event", "text": "The port reopened.", "articles": [1] }] }),
            json!({ "disputes": [
                { "question": "Who won the strike?", "sides": [
                    side("The union", "The union won.", json!([1])),
                    side("The harbour authority", "The authority conceded nothing.", json!([2])),
                ]},
                { "question": "Who conceded?", "sides": [
                    side("The harbour authority", "The authority conceded nothing.", json!([2])),
                    side("The union", "The union won.", json!([1])),
                ]},
                { "question": "Whether ships are moving?", "sides": [
                    side("The union", "Ships are moving.", json!([1])),
                    side("The harbour authority", "Ships are moving.", json!([2])),
                ]},
                { "question": "What the strike cost?", "sides": [
                    side("The union", "Nothing.", json!([1])),
                    side("Shippers", "Millions.", json!([5])),
                ]},
            ]}),
        );
        let briefing = written(&writer, chosen(&articles, &[(1, LONG), (2, LONG)]), &HashMap::new()).await;
        let questions: Vec<&str> = briefing.disputes.iter().map(|dispute| dispute.question.as_str()).collect();
        assert_eq!(questions, ["Who won the strike?"]);
    }

    #[test]
    fn what_rests_on_somebodys_word_is_a_claim_whatever_the_writer_called_it() {
        let notes = notes_from(json!({
            "points": [
                { "kind": "event", "who": "", "text": "The navy said five ships burned." },
                { "kind": "event", "who": "", "text": "Five ships burned." },
            ],
            "figures": [],
        }))
        .unwrap();
        let kinds: Vec<Kind> = notes.points.iter().map(|point| point.kind).collect();
        assert_eq!(kinds, [Kind::Claim, Kind::Event]);
    }

    #[test]
    fn a_writer_is_asked_for_the_words_before_the_articles_they_rest_on() {
        // A model fills in its answer in the order the shape lists the
        // fields. Asked for the citations first, it picks them before it
        // knows what it will say.
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let read: Vec<(Chosen, Notes)> =
            chosen(&articles, &[(1, LONG), (2, LONG)]).into_iter().map(|chosen| (chosen, Notes::default())).collect();
        let order = |shape: &Value, earlier: &str, later: &str| {
            let shape = shape.to_string();
            shape.find(&format!("\"{earlier}\":{{")) < shape.find(&format!("\"{later}\":{{"))
        };
        let overview = overview_job(&read, &sources()).shape;
        assert!(order(&overview, "text", "articles"), "{overview}");
        let reading = read_job(&read[0].0, sources().get("nyt").unwrap()).shape;
        assert!(order(&reading, "points", "figures"), "{reading}");
    }

    #[tokio::test]
    async fn notes_already_taken_are_not_taken_again() {
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let writer = Scripted::new(json!({ "sentences": [] }), json!({ "disputes": [] }));
        let kept = Notes {
            points: vec![Point { kind: Kind::Event, who: String::new(), text: "Kept from before.".to_string() }],
            figures: Vec::new(),
        };
        let known = HashMap::from([(1, kept.clone())]);
        let briefing = written(&writer, chosen(&articles, &[(1, LONG), (2, LONG)]), &known).await;
        assert_eq!(briefing.articles[0].points, kept.points);
        let asked = writer.asked.lock().unwrap();
        assert!(!asked.iter().any(|material| material.starts_with("Source: New York Times")), "{asked:?}");
        assert!(asked.iter().any(|material| material.starts_with("Source: TASS")));
    }

    #[tokio::test]
    async fn a_figure_holds_a_number_and_names_its_article() {
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let writer = Scripted::new(json!({ "sentences": [] }), json!({ "disputes": [] }));
        let briefing = written(&writer, chosen(&articles, &[(1, LONG), (2, LONG)]), &HashMap::new()).await;
        let figures: Vec<(&str, &str, usize)> =
            briefing.figures.iter().map(|figure| (figure.figure.as_str(), figure.who.as_str(), figure.article)).collect();
        // "a long time" counts nothing; each figure is given once, from the first Article that has it.
        assert_eq!(figures, [("9 days of halted shipments", "the harbour authority", 1), ("Three ships waiting", "", 1)]);
    }

    #[tokio::test]
    async fn an_article_seen_only_as_a_summary_is_marked_and_the_writer_is_told() {
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let writer = Scripted::new(json!({ "sentences": [] }), json!({ "disputes": [] }));
        let briefing = written(&writer, chosen(&articles, &[(1, LONG)]), &HashMap::new()).await;
        let seen: Vec<Seen> = briefing.articles.iter().map(|read| read.seen).collect();
        assert_eq!(seen, [Seen::Full, Seen::Summary]);
        let asked = writer.asked.lock().unwrap();
        let tass = asked.iter().find(|material| material.starts_with("Source: TASS")).unwrap();
        assert!(tass.contains("Only this summary"), "{tass}");
    }

    #[tokio::test]
    async fn writing_stops_when_told_to() {
        let articles = [article(1, "nyt", LONG, [1.0, 0.0]), article(2, "tass", LONG, [1.0, 0.0])];
        let writer = Scripted::new(json!({ "sentences": [] }), json!({ "disputes": [] }));
        let chosen = chosen(&articles, &[(1, LONG), (2, LONG)]);
        let stop_at_overview = |step: Step<'_>| !matches!(step, Step::WritingOverview);
        let outcome = write(&writer, chosen, &HashMap::new(), 2, &sources(), &|| 0, &stop_at_overview).await.unwrap();
        assert_eq!(outcome, None);
    }

    #[tokio::test]
    async fn a_story_with_nothing_to_read_cannot_be_briefed() {
        let writer = Scripted::new(json!({}), json!({}));
        let outcome = write(&writer, Vec::new(), &HashMap::new(), 0, &sources(), &|| 0, &|_| true).await;
        assert!(outcome.is_err());
    }
}
