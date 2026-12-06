//! Prints what the Local screen would show for a place, for tuning
//! `local.toml` and `local::NEAR_MILES`.
//!
//!     cargo run --release --example local_report -- <database> "Birmingham, AL" [--fetch] [--rows n]
//!
//! `--fetch` fetches the local Sources that cover the place first.

use bloodhound_lib::gazetteer::Gazetteer;
use bloodhound_lib::local::{self, Fetched, LocalArticleView, LocalSources};
use bloodhound_lib::store::Store;
use bloodhound_lib::{feed, now};
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().position(|arg| arg == name).and_then(|at| args.get(at + 1)).cloned();
    let rows: usize = flag("--rows").map_or(Ok(40), |value| value.parse())?;

    let mut store = Store::open(Path::new(&args[0]))?;
    let gazetteer = Gazetteer::bundled();
    let sources = LocalSources::bundled()?;
    local::set_place(&store, gazetteer, &args[1])?;
    let place = gazetteer.named(&args[1]).expect("just kept");

    let mut fetched = Fetched::default();
    if args.iter().any(|arg| arg == "--fetch") {
        let feeds: Vec<(String, String)> = sources
            .covering(place)
            .into_iter()
            .flat_map(|source| source.source.feeds.iter().map(|feed| (source.source.id.clone(), feed.clone())))
            .collect();
        let results = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(feed::fetch_feeds(feeds, now()));
        fetched.at = Some(now());
        store.atomically(|store| {
            for result in &results {
                match &result.outcome {
                    Ok(articles) => {
                        let mut new = 0;
                        for article in articles {
                            new += usize::from(store.add_local_article(article, now())?);
                        }
                        println!("{:>4} read, {new:>3} new  {}  {}", articles.len(), result.source_id, result.feed_url);
                    }
                    Err(problem) => {
                        println!("FAILED  {}  {}: {problem}", result.source_id, result.feed_url);
                        fetched.problems.insert(result.source_id.clone(), problem.clone());
                    }
                }
            }
            Ok(())
        })?;
    }

    let view = local::view(&store, &sources, gazetteer, &fetched, false, now())?;
    println!("\n{}: {} local Sources", place.label(), view.sources.len());
    println!("  {}", view.sources.iter().map(|source| source.name.as_str()).collect::<Vec<_>>().join(", "));

    let print = |title: &str, articles: &[LocalArticleView]| {
        println!("\n== {title} ({})", articles.len());
        for article in articles.iter().take(rows) {
            let named = match (&article.named, article.miles) {
                (Some(name), Some(miles)) => format!("{name}, {miles} mi"),
                (Some(name), None) => name.clone(),
                (None, _) => String::new(),
            };
            println!("  {:<24} {:<26} {}", named, article.source_name, article.headline);
        }
    };
    print(&format!("Within {} miles", view.close_miles), &view.here);
    print(&format!("Within {} miles", view.miles), &view.near);
    print("Also from these Sources", &view.rest);
    Ok(())
}
