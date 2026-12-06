//! What the interface draws: the home list, search results and the Source
//! list, each built from the database and the Source list.

use crate::beats::{BEATS, Beat};
use crate::desks::{Desk, Desks};
use crate::grouping::Rules;
use crate::ranking::{self, Coverage, Ranked};
use crate::sources::{BLOCS, Bloc, Source, SourceList, WIRES};
use crate::store::{Store, StoredArticle, StoredStory};
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

/// A Blindspot has at least this many Articles, all from one Bloc.
const BLINDSPOT_ARTICLES: usize = 3;
/// The most Stories a search returns.
const SEARCH_LIMIT: usize = 100;

#[derive(Debug, Serialize)]
pub struct HomeView {
    /// The Blocs, in the order of every Story's `coverage.sources_by_bloc`.
    pub blocs: Vec<Bloc>,
    pub beats: Vec<Beat>,
    pub desks: Vec<Desk>,
    /// Open Stories filed under a Beat, and every saved Story, ranked.
    pub stories: Vec<StoryView>,
    /// Open Stories that fit no Beat. They are kept but not listed.
    pub hidden_count: usize,
    pub source_count: usize,
    /// When feeds were last fetched, in seconds since 1970; `None` before the first fetch.
    pub updated_at: Option<i64>,
    pub fetching: bool,
    pub failing: Vec<FailingSource>,
}

#[derive(Debug, Serialize)]
pub struct StoryView {
    pub id: i64,
    pub headline: String,
    pub latest_at: i64,
    pub coverage: Coverage,
    /// Each Source with an Article in the Story, in Bloc order, Wires last.
    pub voices: Vec<Voice>,
    /// The ids of the Beats the Story is filed under, in the Beats' own order.
    pub beats: Vec<String>,
    /// The ids of the Desks the Story sits at: where it happens.
    pub desks: Vec<String>,
    /// For a Blindspot: the id of the one Bloc covering it.
    pub blindspot: Option<String>,
    pub saved: bool,
    /// Never opened, or an Article has arrived since it was.
    pub unread: bool,
    /// Still taking Articles. A saved or searched-for Story may have closed.
    pub open: bool,
}

impl Ranked for StoryView {
    fn coverage(&self) -> &Coverage {
        &self.coverage
    }
    fn latest_at(&self) -> i64 {
        self.latest_at
    }
}

/// One Source's Articles in a Story.
#[derive(Debug, Serialize)]
pub struct Voice {
    pub source_name: String,
    pub country: String,
    pub funder: String,
    /// A Bloc id, or "wires".
    pub bloc_id: String,
    pub state_affiliated: bool,
    pub lean: Option<String>,
    /// The Source's Stances on the Beats this Story is filed under.
    pub stances: Vec<StanceView>,
    pub articles: Vec<ArticleView>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct StanceView {
    /// The Beat's name.
    pub beat: String,
    pub stance: String,
}

#[derive(Debug, Serialize)]
pub struct ArticleView {
    pub headline: String,
    pub url: String,
    pub published_at: i64,
    /// For a Wire's Article: the Sources that ran it as Wire copy.
    pub carried_by: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct FailingSource {
    pub source_name: String,
    pub error: String,
}

/// One Source as the Source list screen shows it.
#[derive(Debug, Serialize)]
pub struct SourceView {
    pub name: String,
    pub country: String,
    pub funder: String,
    /// A Bloc id, or "wires".
    pub bloc_id: String,
    pub state_affiliated: bool,
    pub lean: Option<String>,
    pub stances: Vec<StanceView>,
    pub feed_count: usize,
    /// What went wrong at each feed whose latest fetch failed.
    pub errors: Vec<String>,
    /// Articles fetched from the Source in the last seven days.
    pub articles_this_week: usize,
}

/// The home list.
pub fn view(store: &Store, sources: &SourceList, now: i64, fetching: bool) -> Result<HomeView> {
    let open = open_stories(store, sources, now)?;
    let hidden_count = open.iter().filter(|story| story.beats.is_empty()).count();
    let mut stories: Vec<StoryView> = open.into_iter().filter(|story| !story.beats.is_empty() || story.saved).collect();

    // Saved Stories stay listed after they close.
    let listed: HashSet<i64> = stories.iter().map(|story| story.id).collect();
    let beats = store.story_beats()?;
    for story in store.saved_stories()?.into_iter().filter(|story| !listed.contains(&story.id)) {
        let articles = store.articles_of_story(story.id)?;
        stories.push(story_view(&story, &articles, beats.get(&story.id), sources, now));
    }
    ranking::rank(&mut stories);

    let failing = store
        .failing_feeds()?
        .into_iter()
        .map(|failure| FailingSource {
            source_name: sources.get(&failure.source_id).map_or(failure.source_id.clone(), |source| source.name.clone()),
            error: failure.error,
        })
        .collect();

    Ok(HomeView {
        blocs: BLOCS.to_vec(),
        beats: BEATS.to_vec(),
        desks: Desks::bundled().all(),
        stories,
        hidden_count,
        source_count: sources.all().len(),
        updated_at: store.last_fetched_at()?,
        fetching,
        failing,
    })
}

/// Every open Story, ranked, whether or not it is filed under a Beat.
pub fn open_stories(store: &Store, sources: &SourceList, now: i64) -> Result<Vec<StoryView>> {
    let open_since = now - Rules::default().open_secs;
    let mut articles_of: BTreeMap<i64, Vec<StoredArticle>> = BTreeMap::new();
    for article in store.articles_of_stories_since(open_since)? {
        if let Some(story_id) = article.story_id {
            articles_of.entry(story_id).or_default().push(article);
        }
    }
    let beats = store.story_beats()?;
    let mut stories: Vec<StoryView> = store
        .stories_since(open_since)?
        .iter()
        .filter_map(|story| Some(story_view(story, articles_of.get(&story.id)?, beats.get(&story.id), sources, now)))
        .collect();
    ranking::rank(&mut stories);
    Ok(stories)
}

/// Stories with an Article whose headline has every word of `query`, the
/// latest first. Closed Stories and ones filed under no Beat are included.
pub fn search(store: &Store, sources: &SourceList, query: &str, now: i64) -> Result<Vec<StoryView>> {
    let words: Vec<String> = query.split_whitespace().map(str::to_string).collect();
    let beats = store.story_beats()?;
    let mut stories = Vec::new();
    for story_id in store.search_headlines(&words, SEARCH_LIMIT)? {
        let Some(story) = store.story(story_id)? else { continue };
        let articles = store.articles_of_story(story_id)?;
        stories.push(story_view(&story, &articles, beats.get(&story_id), sources, now));
    }
    Ok(stories)
}

/// Every Source in the list, in the list's order, with how its feeds are doing.
pub fn source_list(store: &Store, sources: &SourceList, now: i64) -> Result<Vec<SourceView>> {
    let fetches = store.feed_fetches()?;
    let counts = store.article_counts_since(now - 7 * 24 * 3600)?;
    Ok(sources
        .all()
        .iter()
        .map(|source| SourceView {
            name: source.name.clone(),
            country: source.country.clone(),
            funder: source.funder.clone(),
            bloc_id: source.bloc.clone(),
            state_affiliated: source.state_affiliated,
            lean: source.lean.clone(),
            stances: stances(source, BEATS.iter().map(|beat| beat.id)),
            feed_count: source.feeds.len(),
            // A feed dropped from the list may still have a row; only current feeds count.
            errors: fetches
                .iter()
                .filter(|fetch| fetch.source_id == source.id && source.feeds.contains(&fetch.feed_url))
                .filter_map(|fetch| fetch.error.clone())
                .collect(),
            articles_this_week: counts.get(&source.id).copied().unwrap_or(0),
        })
        .collect())
}

fn story_view(
    story: &StoredStory,
    articles: &[StoredArticle],
    beats: Option<&Vec<String>>,
    sources: &SourceList,
    now: i64,
) -> StoryView {
    let headline = articles
        .iter()
        .find(|article| Some(article.id) == story.headline_article_id)
        .or(articles.first())
        .map(|article| article.headline.clone())
        .unwrap_or_default();
    let beats: Vec<String> = BEATS
        .iter()
        .filter(|beat| beats.is_some_and(|filed| filed.iter().any(|id| id == beat.id)))
        .map(|beat| beat.id.to_string())
        .collect();
    let coverage = ranking::coverage(articles.iter().map(StoredArticle::counted_source), sources);
    let voices = voices(articles, &beats, sources);

    // Wire copy counts once, as the Wire's Article, so a Story a Wire covers
    // is never a Blindspot: a Wire is no Bloc.
    let article_count: usize = voices.iter().map(|voice| voice.articles.len()).sum();
    let one_bloc = coverage.bloc_count == 1 && coverage.wires == 0;
    let blindspot = (one_bloc && article_count >= BLINDSPOT_ARTICLES)
        .then(|| voices.first().map(|voice| voice.bloc_id.clone()))
        .flatten();

    StoryView {
        id: story.id,
        headline,
        latest_at: story.last_article_at,
        coverage,
        voices,
        beats,
        desks: Desks::bundled().file(articles.iter().map(|article| article.headline.as_str())),
        blindspot,
        saved: story.saved_at.is_some(),
        unread: story.read_at.is_none_or(|read_at| articles.iter().any(|article| article.fetched_at > read_at)),
        open: story.last_article_at >= now - Rules::default().open_secs,
    }
}

/// A Source's Stances on the given Beats, in the Beats' own order.
fn stances<'a>(source: &Source, beat_ids: impl Iterator<Item = &'a str>) -> Vec<StanceView> {
    let wanted: HashSet<&str> = beat_ids.collect();
    BEATS
        .iter()
        .filter(|beat| wanted.contains(beat.id))
        .filter_map(|beat| {
            let stance = source.stances.get(beat.id)?;
            Some(StanceView { beat: beat.name.to_string(), stance: stance.clone() })
        })
        .collect()
}

fn voices(articles: &[StoredArticle], beats: &[String], sources: &SourceList) -> Vec<Voice> {
    let name_of = |id: &str| sources.get(id).map_or(id.to_string(), |source| source.name.clone());
    let in_story: HashMap<i64, &StoredArticle> = articles.iter().map(|article| (article.id, article)).collect();

    // Wire copy is shown under the Article standing as the Wire's own, when
    // that Article is in this Story; the Sources that ran it are listed there.
    let mut carriers: HashMap<i64, Vec<String>> = HashMap::new();
    let mut shown: Vec<&StoredArticle> = Vec::new();
    for article in articles {
        match article.copy_of.filter(|root| in_story.contains_key(root)) {
            Some(root) => carriers.entry(root).or_default().push(name_of(&article.source_id)),
            None => {
                if article.counted_source() != article.source_id {
                    // A copy standing in for a Wire Article that was never fetched.
                    carriers.entry(article.id).or_default().push(name_of(&article.source_id));
                }
                shown.push(article);
            }
        }
    }

    let mut by_source: BTreeMap<(usize, String), Voice> = BTreeMap::new();
    for article in shown {
        let Some(source) = sources.get(article.counted_source()) else { continue };
        let position = BLOCS.iter().position(|bloc| bloc.id == source.bloc).unwrap_or(BLOCS.len());
        let voice = by_source.entry((position, source.name.clone())).or_insert_with(|| Voice {
            source_name: source.name.clone(),
            country: source.country.clone(),
            funder: source.funder.clone(),
            bloc_id: if source.is_wire() { WIRES.to_string() } else { source.bloc.clone() },
            state_affiliated: source.state_affiliated,
            lean: source.lean.clone(),
            stances: stances(source, beats.iter().map(String::as_str)),
            articles: Vec::new(),
        });
        let mut carried_by = carriers.remove(&article.id).unwrap_or_default();
        carried_by.sort();
        carried_by.dedup();
        voice.articles.push(ArticleView {
            headline: article.headline.clone(),
            url: article.url.clone(),
            published_at: article.published_at,
            carried_by,
        });
    }
    by_source.into_values().collect()
}
