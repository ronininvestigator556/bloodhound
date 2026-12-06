//! Prints how real Stories file under Beats, for tuning `beats::FilingRules`
//! and the examples in `beats.toml`.
//!
//!     cargo run --release --example beats_report -- <database> [--at x] [--over x] [--near x] [--k n] [--beat id]

use bloodhound_lib::beats::{BEATS, Examples, Filer, FilingRules};
use bloodhound_lib::embed::ModelEmbedder;
use bloodhound_lib::sources::SourceList;
use bloodhound_lib::store::{Store, StoredArticle};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().position(|arg| arg == name).and_then(|at| args.get(at + 1)).cloned();
    let mut rules = FilingRules::default();
    if let Some(value) = flag("--at") { rules.file_at = value.parse()?; }
    if let Some(value) = flag("--over") { rules.over_off_beat = value.parse()?; }
    if let Some(value) = flag("--near") { rules.near_best = value.parse()?; }
    if let Some(value) = flag("--k") { rules.neighbours = value.parse()?; }
    let only = flag("--beat");
    let rows: usize = flag("--rows").map_or(Ok(14), |value| value.parse())?;

    let store = Store::open(Path::new(&args[0]))?;
    let sources = SourceList::bundled()?;
    let mut embedder = ModelEmbedder::load(Path::new("resources/model"))?;
    let filer = Filer::new(&Examples::bundled()?, &mut embedder, rules)?;
    println!("{rules:?}");

    let articles = store.articles_since(0)?;

    // Sources whose only business is one Beat: nearly all they publish belongs there.
    println!("\n== Specialist Sources: share of Articles filed under their Beat (and under any)");
    for beat in BEATS {
        let (mut total, mut right, mut any) = (0, 0, 0);
        for article in &articles {
            let Some(source) = sources.get(&article.source_id) else { continue };
            let specialist = source.lean.is_none() && source.stances.len() == 1 && source.stances.contains_key(beat.id);
            let Some(vector) = article.embedding.as_deref().filter(|_| specialist) else { continue };
            let filed = filer.file([vector]);
            total += 1;
            right += filed.contains(&beat.id) as usize;
            any += !filed.is_empty() as usize;
        }
        if total > 0 {
            println!("  {:<12} {:>4} Articles  {:>3.0}% under it  {:>3.0}% under any", beat.name, total, 100.0 * right as f32 / total as f32, 100.0 * any as f32 / total as f32);
        }
    }

    let mut by_story: BTreeMap<i64, Vec<&StoredArticle>> = BTreeMap::new();
    for article in &articles {
        if let Some(story) = article.story_id {
            by_story.entry(story).or_default().push(article);
        }
    }
    struct Filed<'a> { headline: &'a str, sources: usize, beats: Vec<&'static str>, likeness: bloodhound_lib::beats::Likeness }
    let mut stories: Vec<Filed> = Vec::new();
    for members in by_story.values() {
        let vectors = members.iter().filter_map(|article| article.embedding.as_deref());
        let Some(likeness) = filer.story_likeness(vectors) else { continue };
        let counted: HashSet<&str> = members.iter().map(|article| article.counted_source()).collect();
        stories.push(Filed { headline: &members[0].headline, sources: counted.len(), beats: filer.beats_for(&likeness), likeness });
    }
    stories.sort_by_key(|story| std::cmp::Reverse(story.sources));
    let filed = stories.iter().filter(|story| !story.beats.is_empty()).count();
    println!("\n{} Stories, {} filed under a Beat, {} hidden", stories.len(), filed, stories.len() - filed);

    let show = |story: &Filed| {
        let best = BEATS.iter().zip(story.likeness.beats).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        println!("  {:>2} src  {:<11} {:.2} off {:.2}  [{}]  {}", story.sources, best.0.id, best.1, story.likeness.off_beat, story.beats.join(","), story.headline.chars().take(90).collect::<String>());
    };
    for beat in BEATS.iter().filter(|beat| only.as_deref().is_none_or(|id| id == beat.id)) {
        let under: Vec<&Filed> = stories.iter().filter(|story| story.beats.contains(&beat.id)).collect();
        println!("\n== {}: {} Stories. Most covered, then every {}th of the rest", beat.name, under.len(), (under.len() / rows).max(1));
        under.iter().take(rows).for_each(|story| show(story));
        println!("  ...");
        under.iter().skip(rows).step_by((under.len() / rows).max(1)).for_each(|story| show(story));
    }
    if only.is_none() {
        let hidden: Vec<&Filed> = stories.iter().filter(|story| story.beats.is_empty()).collect();
        println!("\n== Hidden: {} Stories. Most covered, then a sample", hidden.len());
        hidden.iter().take(rows * 2).for_each(|story| show(story));
        println!("  ...");
        hidden.iter().skip(rows * 2).step_by((hidden.len() / (rows * 2)).max(1)).for_each(|story| show(story));
    }
    Ok(())
}
