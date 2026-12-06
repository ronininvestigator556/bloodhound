//! Prints which open Stories sit at which Desk and which sit at none, for
//! tuning the names in `places.toml`.
//!
//!     cargo run --release --example desks_report -- <database> [--rows n] [--desk id]

use bloodhound_lib::desks::Desks;
use bloodhound_lib::home;
use bloodhound_lib::sources::SourceList;
use bloodhound_lib::store::Store;
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().position(|arg| arg == name).and_then(|at| args.get(at + 1)).cloned();
    let rows: usize = flag("--rows").map_or(Ok(12), |value| value.parse())?;
    let only = flag("--desk");

    let store = Store::open(Path::new(&args[0]))?;
    let sources = SourceList::bundled()?;
    let now = store.last_fetched_at()?.unwrap_or_else(bloodhound_lib::now);
    // The Stories the home list shows: open and filed under a Beat.
    let stories: Vec<home::StoryView> =
        home::open_stories(&store, &sources, now)?.into_iter().filter(|story| !story.beats.is_empty()).collect();
    println!("{} open Stories filed under a Beat", stories.len());

    for desk in Desks::bundled().all() {
        let at: Vec<&home::StoryView> = stories.iter().filter(|story| story.desks.contains(&desk.id)).collect();
        println!("\n== {} ({} Stories)", desk.name, at.len());
        if only.as_ref().is_some_and(|id| *id != desk.id) {
            continue;
        }
        let shown = if only.is_some() { at.len() } else { rows };
        for story in at.iter().take(shown) {
            println!("  {:>3} Sources  [{}]  {}", story.coverage.source_count, story.desks.join(" "), story.headline);
        }
    }

    let nowhere: Vec<&home::StoryView> = stories.iter().filter(|story| story.desks.is_empty()).collect();
    println!("\n== At no Desk ({} Stories)", nowhere.len());
    let shown = if only.as_deref() == Some("none") { nowhere.len() } else { rows * 3 };
    for story in nowhere.iter().take(shown) {
        println!("  {:>3} Sources  {}", story.coverage.source_count, story.headline);
    }
    Ok(())
}
