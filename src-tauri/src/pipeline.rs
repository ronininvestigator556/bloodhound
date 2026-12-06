//! Taking fetched Articles in: store them, collapse Wire copy, and group
//! them into Stories.

use crate::beats::Filer;
use crate::embed::{Embedder, article_text};
use crate::feed::FeedResult;
use crate::grouping::{Grouper, OpenStory, Rules};
use crate::sources::SourceList;
use crate::store::{Store, StoredArticle};
use crate::wire::{Collapser, Incoming, credited_wire};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What one round of fetching brought in.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Intake {
    pub new_articles: usize,
    pub failed_feeds: usize,
}

/// Stores what the feeds returned and places every new Article.
pub fn take_in(
    store: &mut Store,
    sources: &SourceList,
    embedder: &mut dyn Embedder,
    results: &[FeedResult],
    rules: Rules,
    now: i64,
) -> Result<Intake> {
    let mut intake = Intake::default();
    let new_ids = store.atomically(|store| {
        let mut new_ids = Vec::new();
        for result in results {
            match &result.outcome {
                Ok(articles) => {
                    store.record_fetch(&result.source_id, &result.feed_url, now, None)?;
                    for article in articles {
                        if let Some(id) = store.add_article(article, now)? {
                            new_ids.push(id);
                        }
                    }
                }
                Err(error) => {
                    store.record_fetch(&result.source_id, &result.feed_url, now, Some(error))?;
                    intake.failed_feeds += 1;
                }
            }
        }
        Ok(new_ids)
    })?;
    intake.new_articles = new_ids.len();

    collapse_wire_copy(store, sources, &new_ids, rules.open_secs)?;
    group(store, sources, embedder, rules)?;
    Ok(intake)
}

/// Files under Beats every Story with an Article published at or after
/// `since`. A Story's filing follows its Articles, so it can change as more
/// arrive.
pub fn file_under_beats(store: &mut Store, filer: &Filer, since: i64) -> Result<()> {
    let mut vectors_of: BTreeMap<i64, Vec<Vec<f32>>> = BTreeMap::new();
    for article in store.articles_of_stories_since(since)? {
        if let (Some(story_id), Some(vector)) = (article.story_id, article.embedding) {
            vectors_of.entry(story_id).or_default().push(vector);
        }
    }
    store.atomically(|store| {
        for (story_id, vectors) in &vectors_of {
            store.set_story_beats(*story_id, &filer.file(vectors.iter().map(Vec::as_slice)))?;
        }
        Ok(())
    })
}

/// Throws away all grouping and redoes it from the stored Articles under
/// `rules`. For tuning against real news; the app itself never regroups.
pub fn regroup(store: &mut Store, sources: &SourceList, embedder: &mut dyn Embedder, rules: Rules) -> Result<()> {
    store.clear_grouping()?;
    group(store, sources, embedder, rules)
}

/// Decides, for each new Article, whether it is Wire copy and of what.
fn collapse_wire_copy(store: &mut Store, sources: &SourceList, new_ids: &[i64], window_secs: i64) -> Result<()> {
    if new_ids.is_empty() {
        return Ok(());
    }
    let new_ids: BTreeSet<i64> = new_ids.iter().copied().collect();
    let wires: Vec<_> = sources.wires().collect();

    let mut earliest_new = i64::MAX;
    for &id in &new_ids {
        if let Some(article) = store.article(id)? {
            earliest_new = earliest_new.min(article.published_at);
        }
    }
    let articles = store.articles_since(earliest_new - window_secs)?;

    store.atomically(|store| {
        let mut collapser = Collapser::new(window_secs);
        for article in &articles {
            let is_new = new_ids.contains(&article.id);
            let own_wire = sources.is_wire(&article.source_id).then_some(article.source_id.as_str());
            // An Article seen in an earlier round keeps the decision made then.
            let credited = match (own_wire, is_new) {
                (Some(_), _) => None,
                (None, true) => credited_wire(article.byline.as_deref(), &article.summary, &wires),
                (None, false) => article.wire_id.as_deref(),
            };
            let markings = collapser.admit(Incoming {
                id: article.id,
                headline: &article.headline,
                published_at: article.published_at,
                own_wire,
                credited,
            });
            for marking in &markings {
                store.record_marking(marking)?;
            }
        }
        Ok(())
    })
}

/// Places every Article that has no Story yet.
fn group(store: &mut Store, sources: &SourceList, embedder: &mut dyn Embedder, rules: Rules) -> Result<()> {
    let mut waiting = store.ungrouped_articles()?;
    if waiting.is_empty() {
        return Ok(());
    }

    let texts: Vec<String> = waiting
        .iter()
        .filter(|article| article.embedding.is_none())
        .map(|article| article_text(&article.headline, &article.summary))
        .collect();
    let mut vectors = embedder.embed(&texts)?.into_iter();
    for article in waiting.iter_mut().filter(|article| article.embedding.is_none()) {
        article.embedding = vectors.next();
    }

    let earliest = waiting.first().map_or(0, |article| article.published_at);
    let members = store.articles_of_stories_since(earliest - rules.open_secs)?;

    store.atomically(|store| {
        // The Articles of each open Story, in the order the grouper holds them.
        let mut articles_of: HashMap<i64, Vec<StoredArticle>> = HashMap::new();
        let mut open: Vec<OpenStory> = Vec::new();
        for member in members {
            let (Some(story_id), Some(vector)) = (member.story_id, member.embedding.as_deref()) else { continue };
            match open.iter_mut().find(|story| story.id == story_id) {
                Some(story) => story.add(vector, member.published_at),
                None => {
                    let mut story = OpenStory::new(story_id);
                    story.add(vector, member.published_at);
                    open.push(story);
                }
            }
            articles_of.entry(story_id).or_default().push(member);
        }

        let mut grouper = Grouper::new(rules, open);
        let mut touched = BTreeSet::new();
        for article in waiting {
            let Some(vector) = article.embedding.clone() else { continue };
            store.set_embedding(article.id, &vector)?;
            let story_id = match grouper.place(&vector, article.published_at) {
                Some(story_id) => story_id,
                None => store.create_story()?,
            };
            grouper.add(story_id, &vector, article.published_at);
            store.put_in_story(article.id, story_id)?;
            articles_of.entry(story_id).or_default().push(article);
            touched.insert(story_id);
        }

        // Stories that started apart and have grown alike become one.
        for (absorbed, into) in grouper.merge_alike() {
            store.merge_stories(absorbed, into)?;
            let moved = articles_of.remove(&absorbed).unwrap_or_default();
            articles_of.entry(into).or_default().extend(moved);
            touched.remove(&absorbed);
            touched.insert(into);
        }

        for story_id in touched {
            let headline = grouper.story(story_id).and_then(|story| headline_article(story, &articles_of[&story_id], sources));
            store.refresh_story(story_id, headline)?;
        }
        Ok(())
    })
}

/// The Article whose headline names a Story: the most typical Wire Article
/// if a Wire covers it, since a Wire's wording belongs to no Bloc, and
/// otherwise the most typical Article of all.
fn headline_article(story: &OpenStory, articles: &[StoredArticle], sources: &SourceList) -> Option<i64> {
    let originals = || (0..articles.len()).filter(|&position| articles[position].copy_of.is_none());
    let from_wires = originals().filter(|&position| sources.is_wire(articles[position].counted_source()));
    story
        .most_typical(from_wires)
        .or_else(|| story.most_typical(originals()))
        .or_else(|| story.most_typical(0..articles.len()))
        .map(|position| articles[position].id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::FetchedArticle;
    use crate::home;
    use crate::text;

    const HOUR: i64 = 3600;
    const NOW: i64 = 1_796_364_000;

    /// Stands in for the model: Articles sharing most of their words point
    /// the same way. Enough to exercise the pipeline; says nothing about how
    /// well the real model groups.
    struct WordEmbedder;

    impl Embedder for WordEmbedder {
        fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            Ok(texts
                .iter()
                .map(|text| {
                    let mut vector = vec![0.0f32; 512];
                    for word in text::words(text) {
                        let slot = word.bytes().fold(7usize, |hash, byte| hash.wrapping_mul(31).wrapping_add(byte as usize));
                        vector[slot % 512] += 1.0;
                    }
                    vector
                })
                .collect())
        }
    }

    fn rules() -> Rules {
        Rules { join_at: 0.6, nearest_at: 0.6, merge_at: 0.9, within: 1.0, open_secs: 48 * HOUR }
    }

    fn article(source: &str, headline: &str, byline: Option<&str>, hours_ago: i64) -> FetchedArticle {
        FetchedArticle {
            source_id: source.into(),
            url: format!("https://example.com/{source}/{}", headline.replace(' ', "-")),
            headline: headline.into(),
            summary: String::new(),
            byline: byline.map(str::to_string),
            published_at: NOW - hours_ago * HOUR,
        }
    }

    fn fetched(articles: Vec<FetchedArticle>) -> Vec<FeedResult> {
        articles
            .into_iter()
            .map(|article| FeedResult {
                source_id: article.source_id.clone(),
                feed_url: format!("https://example.com/{}/feed/{}", article.source_id, article.published_at),
                outcome: Ok(vec![article]),
            })
            .collect()
    }

    fn take(store: &mut Store, articles: Vec<FetchedArticle>) -> Intake {
        let sources = SourceList::bundled().unwrap();
        take_in(store, &sources, &mut WordEmbedder, &fetched(articles), rules(), NOW).unwrap()
    }

    fn home_list(store: &Store) -> Vec<home::StoryView> {
        home::open_stories(store, &SourceList::bundled().unwrap(), NOW).unwrap()
    }

    const STRIKE: &str = "Russian missile strike on Kyiv kills eight people overnight";
    const STRIKE_RETOLD: &str = "Eight people killed in overnight Russian missile strike on Kyiv";
    const RATES: &str = "India central bank raises key interest rate to six percent";

    #[test]
    fn articles_from_different_sources_about_one_event_become_one_story() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![
            article("bbc", STRIKE, None, 3),
            article("tass", STRIKE_RETOLD, None, 2),
            article("the-hindu", RATES, None, 1),
        ]);
        let stories = home_list(&store);
        assert_eq!(stories.len(), 2);
        assert_eq!(stories[0].coverage.bloc_count, 2, "the strike, covered by Europe and Russia, ranks first");
        assert_eq!(stories[1].headline, RATES);
    }

    #[test]
    fn a_later_fetch_adds_to_a_story_that_is_still_open() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![article("bbc", STRIKE, None, 3)]);
        let intake = take(&mut store, vec![article("bbc", STRIKE, None, 3), article("tass", STRIKE_RETOLD, None, 1)]);
        assert_eq!(intake.new_articles, 1);
        let stories = home_list(&store);
        assert_eq!(stories.len(), 1);
        assert_eq!(stories[0].coverage.source_count, 2);
    }

    #[test]
    fn wire_copy_carried_by_several_sources_counts_once_for_the_wire() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![
            article("reuters", STRIKE, None, 4),
            article("scmp", STRIKE, Some("Reuters"), 3),
            article("dawn", STRIKE, Some("Reuters"), 3),
            article("japan-times", STRIKE, None, 2),
            article("tass", STRIKE_RETOLD, None, 1),
        ]);
        let stories = home_list(&store);
        assert_eq!(stories.len(), 1);
        let coverage = &stories[0].coverage;
        assert_eq!(coverage.wires, 1);
        assert_eq!(coverage.bloc_count, 1, "only Russia wrote its own Article");
        assert_eq!(coverage.source_count, 2, "Reuters and TASS");

        let reuters = stories[0].voices.iter().find(|voice| voice.source_name == "Reuters").unwrap();
        assert_eq!(reuters.articles.len(), 1);
        assert_eq!(reuters.articles[0].carried_by, ["Dawn", "Japan Times", "South China Morning Post"]);
    }

    #[test]
    fn copy_of_a_wire_with_no_feed_still_counts_for_that_wire() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![
            article("scmp", STRIKE, Some("Agence France-Presse"), 3),
            article("dawn", STRIKE, Some("AFP"), 2),
        ]);
        let stories = home_list(&store);
        assert_eq!(stories.len(), 1);
        assert_eq!(stories[0].coverage.wires, 1);
        assert_eq!(stories[0].coverage.bloc_count, 0);
        assert_eq!(stories[0].voices[0].source_name, "AFP");
    }

    #[test]
    fn a_story_takes_its_headline_from_a_wire_when_one_covers_it() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![article("tass", STRIKE_RETOLD, None, 3), article("reuters", STRIKE, None, 2)]);
        assert_eq!(home_list(&store)[0].headline, STRIKE);
    }

    #[test]
    fn stories_that_grow_alike_are_merged_and_only_one_stays_in_the_home_list() {
        // Two accounts of one summit start too far apart to join. Later
        // Articles join one or the other and pull the two Stories together.
        let mut store = Store::in_memory().unwrap();
        let sources = SourceList::bundled().unwrap();
        let merge_readily = Rules { merge_at: 0.3, ..rules() };
        let articles = vec![
            article("bbc", "summit leaders sign trade accord", None, 6),
            article("tass", "protest crowds gather outside venue", None, 5),
            article("guardian", "summit leaders sign trade accord protest crowds", None, 4),
            article("rt", "protest crowds gather outside venue summit leaders", None, 3),
        ];
        take_in(&mut store, &sources, &mut WordEmbedder, &fetched(articles), merge_readily, NOW).unwrap();

        let stories = home_list(&store);
        assert_eq!(stories.len(), 1);
        assert_eq!(stories[0].coverage.source_count, 4);
        assert_eq!(stories[0].coverage.bloc_count, 2);
    }

    #[test]
    fn a_failing_feed_is_counted_and_the_rest_still_come_in() {
        let mut store = Store::in_memory().unwrap();
        let sources = SourceList::bundled().unwrap();
        let mut results = fetched(vec![article("bbc", STRIKE, None, 1)]);
        results.push(FeedResult {
            source_id: "tass".into(),
            feed_url: "https://tass.com/rss/v2.xml".into(),
            outcome: Err("the site answered 503".into()),
        });
        let intake = take_in(&mut store, &sources, &mut WordEmbedder, &results, rules(), NOW).unwrap();
        assert_eq!(intake, Intake { new_articles: 1, failed_feeds: 1 });
        assert_eq!(store.failing_feeds().unwrap()[0].source_id, "tass");
    }

    #[test]
    fn a_story_that_has_gone_two_days_without_an_article_leaves_the_home_list_but_is_kept() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![article("bbc", STRIKE, None, 60)]);
        assert!(home_list(&store).is_empty());
        assert_eq!(store.articles_since(0).unwrap().len(), 1);
    }

    // --- Stage 2: Beats, Blindspots, saved and read ---------------------

    /// Takes Articles in, files the Stories under Beats, and returns the home list.
    fn take_and_file(store: &mut Store, articles: Vec<FetchedArticle>) -> home::HomeView {
        take(store, articles);
        let filer = Filer::new(&crate::beats::Examples::bundled().unwrap(), &mut WordEmbedder, Default::default()).unwrap();
        file_under_beats(store, &filer, 0).unwrap();
        home::view(store, &SourceList::bundled().unwrap(), NOW, false).unwrap()
    }

    // Worded like examples in `beats.toml`, so the stand-in model can file them.
    const BITCOIN: &str = "Bitcoin falls below $60,000 as traders cut risk";
    const CUP_FINAL: &str = "Team wins championship final in extra time";

    #[test]
    fn a_story_is_filed_under_its_beat_and_one_that_fits_none_is_hidden_but_kept() {
        let mut store = Store::in_memory().unwrap();
        let home = take_and_file(&mut store, vec![article("bbc", BITCOIN, None, 2), article("bbc", CUP_FINAL, None, 1)]);
        assert_eq!(home.stories.len(), 1);
        assert_eq!(home.stories[0].headline, BITCOIN);
        assert_eq!(home.stories[0].beats, ["crypto"]);
        assert_eq!(home.hidden_count, 1);
        assert_eq!(home_list(&store).len(), 2, "the hidden Story is still there");
        let found = home::search(&store, &SourceList::bundled().unwrap(), "championship final", NOW).unwrap();
        assert_eq!(found.len(), 1, "and search still finds it");
        assert!(found[0].beats.is_empty());
    }

    #[test]
    fn three_articles_all_from_one_bloc_make_a_blindspot() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![
            article("the-hindu", RATES, None, 3),
            article("times-of-india", "India central bank raises key interest rate to six percent in surprise", None, 2),
        ]);
        assert_eq!(home_list(&store)[0].blindspot, None, "two Articles are too few");

        take(&mut store, vec![article("ndtv", "Key interest rate raised to six percent by India central bank", None, 1)]);
        let stories = home_list(&store);
        assert_eq!(stories.len(), 1);
        assert_eq!(stories[0].blindspot.as_deref(), Some("india"));

        take(&mut store, vec![article("bbc", "India central bank raises key interest rate to six percent", None, 1)]);
        assert_eq!(home_list(&store)[0].blindspot, None, "a second Bloc ends it");
    }

    #[test]
    fn a_story_a_wire_covers_is_not_a_blindspot() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![
            article("the-hindu", RATES, None, 3),
            article("times-of-india", "India central bank raises key interest rate to six percent in surprise", None, 2),
            article("reuters", "India central bank raises its key interest rate to six percent", None, 1),
        ]);
        let stories = home_list(&store);
        assert_eq!(stories.len(), 1);
        assert_eq!(stories[0].blindspot, None);
    }

    #[test]
    fn a_story_is_unread_until_opened_and_again_when_an_article_arrives() {
        let mut store = Store::in_memory().unwrap();
        take(&mut store, vec![article("bbc", STRIKE, None, 3)]);
        let story = home_list(&store)[0].id;
        assert!(home_list(&store)[0].unread);

        store.set_read(story, Some(NOW + 60)).unwrap();
        assert!(!home_list(&store)[0].unread);

        // The next round of fetching, an hour later, brings another Article.
        let sources = SourceList::bundled().unwrap();
        let later = fetched(vec![article("tass", STRIKE_RETOLD, None, 0)]);
        take_in(&mut store, &sources, &mut WordEmbedder, &later, rules(), NOW + HOUR).unwrap();
        assert!(home_list(&store)[0].unread);
    }

    #[test]
    fn a_saved_story_stays_on_the_home_list_after_it_closes_and_without_a_beat() {
        let mut store = Store::in_memory().unwrap();
        let home = take_and_file(&mut store, vec![article("bbc", CUP_FINAL, None, 1)]);
        assert!(home.stories.is_empty());
        let story = home_list(&store)[0].id;
        store.set_saved(story, Some(NOW)).unwrap();

        let a_week_on = NOW + 7 * 24 * HOUR;
        let home = home::view(&store, &SourceList::bundled().unwrap(), a_week_on, false).unwrap();
        assert_eq!(home.stories.len(), 1);
        assert!(home.stories[0].saved && !home.stories[0].open);
    }

    #[test]
    fn a_source_shows_its_stance_only_on_the_storys_beats() {
        let mut store = Store::in_memory().unwrap();
        let home = take_and_file(&mut store, vec![article("coindesk", BITCOIN, None, 1), article("sec", BITCOIN, None, 1)]);
        let stances: Vec<(&str, &str)> = home.stories[0]
            .voices
            .iter()
            .flat_map(|voice| voice.stances.iter().map(|stance| (voice.source_name.as_str(), stance.stance.as_str())))
            .collect();
        assert!(stances.contains(&("CoinDesk", "industry press")), "{stances:?}");
        // The SEC also has a Stance on Finance, which this Story is not filed under.
        assert_eq!(stances.iter().filter(|(source, _)| source.starts_with("US Securities")).count(), 1, "{stances:?}");
    }

    #[test]
    fn the_source_list_reports_each_sources_failing_feeds() {
        let mut store = Store::in_memory().unwrap();
        let sources = SourceList::bundled().unwrap();
        let bbc_feed = sources.get("bbc").unwrap().feeds[0].clone();
        let results = vec![FeedResult { source_id: "bbc".into(), feed_url: bbc_feed, outcome: Err("the site answered 503".into()) }];
        take_in(&mut store, &sources, &mut WordEmbedder, &results, rules(), NOW).unwrap();
        let list = home::source_list(&store, &sources, NOW).unwrap();
        assert_eq!(list.len(), sources.all().len());
        let bbc = list.iter().find(|source| source.name == "BBC News").unwrap();
        assert_eq!(bbc.errors, ["the site answered 503"]);
        assert!(list.iter().filter(|source| source.name != "BBC News").all(|source| source.errors.is_empty()));
    }
}
