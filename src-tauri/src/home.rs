//! The home list: open Stories, ranked, each with its coverage by Bloc.

use crate::grouping::Rules;
use crate::ranking::{self, Coverage, Ranked};
use crate::sources::{BLOCS, Bloc, SourceList, WIRES};
use crate::store::{Store, StoredArticle};
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Serialize)]
pub struct HomeView {
    /// The Blocs, in the order of every Story's `coverage.sources_by_bloc`.
    pub blocs: Vec<Bloc>,
    pub stories: Vec<StoryView>,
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
    pub articles: Vec<ArticleView>,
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

pub fn view(store: &Store, sources: &SourceList, now: i64, fetching: bool) -> Result<HomeView> {
    let open_since = now - Rules::default().open_secs;
    let mut articles_of: BTreeMap<i64, Vec<StoredArticle>> = BTreeMap::new();
    for article in store.articles_of_stories_since(open_since)? {
        if let Some(story_id) = article.story_id {
            articles_of.entry(story_id).or_default().push(article);
        }
    }

    let mut stories = Vec::new();
    for story in store.stories_since(open_since)? {
        let Some(articles) = articles_of.get(&story.id) else { continue };
        let headline = articles
            .iter()
            .find(|article| Some(article.id) == story.headline_article_id)
            .or(articles.first())
            .map(|article| article.headline.clone())
            .unwrap_or_default();
        stories.push(StoryView {
            id: story.id,
            headline,
            latest_at: story.last_article_at,
            coverage: ranking::coverage(articles.iter().map(StoredArticle::counted_source), sources),
            voices: voices(articles, sources),
        });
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
        stories,
        source_count: sources.all().len(),
        updated_at: store.last_fetched_at()?,
        fetching,
        failing,
    })
}

fn voices(articles: &[StoredArticle], sources: &SourceList) -> Vec<Voice> {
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
