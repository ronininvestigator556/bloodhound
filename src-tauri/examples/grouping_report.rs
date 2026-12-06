//! Prints how real Articles group into Stories, for judging and tuning the
//! grouping rules by eye.
//!
//!   cargo run --release --example grouping_report -- <database> [--fetch] [--join 0.72] [--nearest 0.76]
//!   ... -- <database> --pairs kim,korea       how alike the matching Articles are, pair by pair
//!   ... -- <database> --score labels.txt      score a grid of rules against hand-labelled events
//!
//! `--fetch` first fetches every feed into the database. Grouping is then
//! redone from scratch under the given rules, so the same Articles can be
//! compared under different numbers. Use a scratch database, not the app's.

use anyhow::{Context, Result};
use bloodhound_lib::embed::ModelEmbedder;
use bloodhound_lib::grouping::{Rules, cosine};
use bloodhound_lib::sources::SourceList;
use bloodhound_lib::store::{Store, StoredArticle};
use bloodhound_lib::{feed, home, now, pipeline};
use bloodhound_lib::grouping::Grouper;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let database = args.first().context("give the path of a scratch database")?;
    let flag = |name: &str| args.iter().position(|arg| arg == name);
    let number = |name: &str, default: f32| -> f32 {
        flag(name).and_then(|at| args.get(at + 1)).and_then(|value| value.parse().ok()).unwrap_or(default)
    };
    let defaults = Rules::default();
    let rules = Rules { join_at: number("--join", defaults.join_at), nearest_at: number("--nearest", defaults.nearest_at), ..defaults };

    let sources = SourceList::bundled()?;
    let mut store = Store::open(Path::new(database))?;
    let model_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/model");
    let mut embedder = ModelEmbedder::load(&model_dir)?;

    if flag("--fetch").is_some() {
        let results = tauri::async_runtime::block_on(feed::fetch_all(&sources, now()));
        for result in &results {
            match &result.outcome {
                Ok(articles) => eprintln!("{:>4} items  {}", articles.len(), result.source_id),
                Err(error) => eprintln!("FAILED      {}: {error}", result.source_id),
            }
        }
        let started = std::time::Instant::now();
        let intake = pipeline::take_in(&mut store, &sources, &mut embedder, &results, rules, now())?;
        eprintln!("{} new Articles, {} failed feeds, placed in {:.1?}", intake.new_articles, intake.failed_feeds, started.elapsed());
    }

    // `--pairs word,word` prints how alike the Articles whose headlines
    // contain any of the words are, pair by pair, and stops.
    if let Some(words) = flag("--pairs").and_then(|at| args.get(at + 1)) {
        let words: Vec<String> = words.split(',').map(str::to_lowercase).collect();
        let chosen: Vec<StoredArticle> = store
            .articles_since(0)?
            .into_iter()
            .filter(|article| words.iter().any(|word| article.headline.to_lowercase().contains(word)))
            .filter(|article| article.embedding.is_some())
            .take(40)
            .collect();
        for (index, article) in chosen.iter().enumerate() {
            println!("{index:>2} {:<16} {}", article.source_id, article.headline.chars().take(100).collect::<String>());
        }
        print!("\n   ");
        for index in 0..chosen.len() {
            print!("{index:>3}");
        }
        println!();
        for (index, a) in chosen.iter().enumerate() {
            print!("{index:>2} ");
            for b in &chosen {
                let likeness = cosine(a.embedding.as_ref().unwrap(), b.embedding.as_ref().unwrap());
                print!("{:>3}", (likeness * 100.0).round() as i32);
            }
            println!();
        }
        return Ok(());
    }

    // `--score labels.txt` tries many rule settings against hand-labelled
    // events and prints how each does, then stops. See `score` below.
    if let Some(labels) = flag("--score").and_then(|at| args.get(at + 1)) {
        return score(&store, Path::new(labels));
    }

    pipeline::regroup(&mut store, &sources, &mut embedder, rules)?;

    let view = home::view(&store, &sources, now(), false)?;
    let mut articles_of: BTreeMap<i64, Vec<StoredArticle>> = BTreeMap::new();
    for article in store.articles_since(0)? {
        if let Some(story_id) = article.story_id {
            articles_of.entry(story_id).or_default().push(article);
        }
    }

    let total: usize = articles_of.values().map(Vec::len).sum();
    let shared = view.stories.iter().filter(|story| articles_of[&story.id].len() > 1).count();
    println!("join_at {}  nearest_at {}", rules.join_at, rules.nearest_at);
    println!("{total} Articles in {} Stories ever; {} open Stories, {shared} with more than one Article\n", articles_of.len(), view.stories.len());

    let centroid = |articles: &[StoredArticle]| -> Vec<f32> {
        let mut sum = vec![0.0f32; 384];
        for vector in articles.iter().filter_map(|article| article.embedding.as_ref()) {
            for (total, value) in sum.iter_mut().zip(vector) {
                *total += value;
            }
        }
        sum
    };

    for story in &view.stories {
        let articles = &articles_of[&story.id];
        if articles.len() < 2 {
            continue;
        }
        let middle = centroid(articles);
        println!(
            "== {} Blocs, {} Sources, {} Articles: {}",
            story.coverage.bloc_count,
            story.coverage.source_count,
            articles.len(),
            story.headline
        );
        for article in articles {
            let likeness = article.embedding.as_ref().map_or(0.0, |vector| cosine(vector, &middle));
            let wire = match (&article.wire_id, article.copy_of) {
                (Some(wire), Some(_)) => format!(" [copy of {wire}]"),
                (Some(wire), None) => format!(" [stands in for {wire}]"),
                _ => String::new(),
            };
            println!("   {likeness:.2} {:<18}{wire} {}", article.source_id, article.headline);
        }
    }

    // Pairs of open Stories that nearly joined: the likeliest wrong splits.
    println!("\n== Stories that nearly joined");
    let open: Vec<(i64, &str, Vec<f32>)> =
        view.stories.iter().map(|story| (story.id, story.headline.as_str(), centroid(&articles_of[&story.id]))).collect();
    let mut near = Vec::new();
    for (index, a) in open.iter().enumerate() {
        for b in &open[index + 1..] {
            let likeness = cosine(&a.2, &b.2);
            if likeness >= rules.join_at - 0.08 {
                near.push((likeness, a.1, b.1));
            }
        }
    }
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (likeness, a, b) in near.iter().take(80) {
        println!("   {likeness:.2}  {a}\n         {b}");
    }
    Ok(())
}

/// Scores rule settings against events labelled by headline words.
///
/// The labels file has one event per line: `name = words ; words`. A headline
/// belongs to the first event one of whose groups it matches, a group being
/// words joined by `+` that must all appear. For each setting this prints:
/// how much of each event landed in one Story (`whole`, 1.0 is best), how
/// many Stories mix Articles of two events (`mixed`), and how many Articles
/// with no label sit in a labelled event's Story (`strays`: some are fair,
/// since labels are rough, so read it as a trend, not a count of errors).
fn score(store: &Store, labels: &Path) -> Result<()> {
    let events: Vec<(String, Vec<Vec<String>>)> = std::fs::read_to_string(labels)?
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, groups)| {
            let groups = groups
                .split(';')
                .map(|group| group.split('+').map(|word| word.trim().to_lowercase()).collect())
                .collect();
            (name.trim().to_string(), groups)
        })
        .collect();
    let articles = store.articles_since(0)?;
    let label_of = |headline: &str| -> Option<usize> {
        let headline = headline.to_lowercase();
        events.iter().position(|(_, groups)| groups.iter().any(|group| group.iter().all(|word| headline.contains(word))))
    };
    let labels: Vec<Option<usize>> = articles.iter().map(|article| label_of(&article.headline)).collect();
    println!("{} Articles, {} labelled across {} events", articles.len(), labels.iter().flatten().count(), events.len());

    let vectors: Vec<Vec<f32>> = articles.iter().map(|article| article.embedding.clone().unwrap_or_default()).collect();

    {

        println!("   join nearest merge within stories  shared   whole  mixed  strays  largest");
        let joins: &[f32] = &[0.70, 0.72, 0.74];
        let merges: &[f32] = &[2.0, 0.78, 0.74, 0.70];
        for &join_at in joins {
            for within in [0.75f32, 0.80, 0.85] {
            for nearest_offset in [0.04f32] {
              for &merge_at in merges {
                let nearest_at = if nearest_offset < 0.0 { -1.0 } else { join_at + nearest_offset };
                let rules = Rules { join_at, nearest_at, merge_at, within, ..Rules::default() };
                let mut grouper = Grouper::new(rules, Vec::new());
                let mut story_of = Vec::with_capacity(articles.len());
                let mut next = 0i64;
                for (article, vector) in articles.iter().zip(&vectors) {
                    let story = grouper.place(vector, article.published_at).unwrap_or_else(|| {
                        next += 1;
                        next
                    });
                    grouper.add(story, vector, article.published_at);
                    story_of.push(story);
                }
                for (absorbed, into) in grouper.merge_alike() {
                    for story in story_of.iter_mut().filter(|story| **story == absorbed) {
                        *story = into;
                    }
                }
                let mut sizes: HashMap<i64, usize> = HashMap::new();
                let mut labelled: HashMap<i64, HashMap<Option<usize>, usize>> = HashMap::new();
                for (story, label) in story_of.iter().zip(&labels) {
                    *sizes.entry(*story).or_default() += 1;
                    *labelled.entry(*story).or_default().entry(*label).or_default() += 1;
                }
                let shared = sizes.values().filter(|&&size| size > 1).count();
                let mut whole = 0.0;
                for event in 0..events.len() {
                    let total = labels.iter().filter(|label| **label == Some(event)).count();
                    let largest = labelled.values().filter_map(|counts| counts.get(&Some(event))).max().copied().unwrap_or(0);
                    if total > 0 {
                        whole += largest as f32 / total as f32;
                    }
                }
                let present = (0..events.len()).filter(|event| labels.contains(&Some(*event))).count();
                let mixed = labelled.values().filter(|counts| counts.keys().flatten().count() > 1).count();
                let strays: usize = labelled
                    .values()
                    .filter(|counts| counts.keys().flatten().count() >= 1)
                    .map(|counts| counts.get(&None).copied().unwrap_or(0))
                    .sum();
                println!(
                    "   {join_at:.2}  {:>6}  {merge_at:.2}  {within:.2} {:>7}  {shared:>6}   {:.3}  {mixed:>5}  {strays:>6}  {:>7}",
                    if nearest_at < 0.0 { "-".to_string() } else { format!("{nearest_at:.2}") },
                    sizes.len(),
                    whole / present as f32,
                    sizes.values().max().copied().unwrap_or(0),
                );
              }
            }
            }
        }
    }
    Ok(())
}
