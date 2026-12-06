//! Local news: the Articles of the local Sources that cover the place the
//! owner has typed in.
//!
//! A local Source is an outlet for one part of the country (`local.toml` at
//! the repo root). It has no Perspective and its Articles never join a
//! Story, so nothing here reaches a coverage bar, a Blindspot or a Briefing.
//! Where the owner is comes only from what they type (see `docs/adr/0002`).

use crate::gazetteer::{Gazetteer, Place};
use crate::store::{Store, StoredLocalArticle};
use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// How far from the owner a place still counts as nearby.
pub const NEAR_MILES: f32 = 25.0;
/// Places this close are shown first, apart from the rest of what is nearby.
pub const CLOSE_MILES: f32 = 10.0;
/// How long a local Article stays on the screen.
const SHOWN_SECS: i64 = 7 * 24 * 3600;
/// The most Articles shown in each of the two lists.
const MOST: usize = 100;
/// The setting that holds where the owner is, as "Birmingham, AL".
const PLACE_SETTING: &str = "local_place";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalSource {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub owner: Option<String>,
    /// The town or city at the middle of what it covers, as "Birmingham, AL".
    pub around: String,
    /// How far from there it covers.
    #[serde(default)]
    pub miles: Option<f32>,
    /// True when it covers its whole state instead.
    #[serde(default)]
    pub statewide: bool,
    pub feeds: Vec<String>,
}

/// A local Source and the place it is centred on.
#[derive(Debug, Clone)]
pub struct Covering {
    pub source: LocalSource,
    pub around: Place,
}

impl Covering {
    /// Whether the Source is shown to someone at `place`: it covers the
    /// place, or it is centred on somewhere near it.
    fn covers(&self, place: &Place) -> bool {
        if self.source.statewide {
            return self.around.state == place.state;
        }
        self.around.miles_to(place) <= self.source.miles.unwrap_or(0.0).max(NEAR_MILES)
    }

    /// Whether everything the Source publishes is nearby news for someone at
    /// `place`: it covers a small patch, and the patch is close.
    fn is_nearby_patch(&self, place: &Place) -> bool {
        !self.source.statewide
            && self.source.miles.is_some_and(|miles| miles <= NEAR_MILES)
            && self.around.miles_to(place) <= NEAR_MILES
    }
}

#[derive(Debug, Clone)]
pub struct LocalSources {
    sources: Vec<Covering>,
}

#[derive(Deserialize)]
struct LocalFile {
    source: Vec<LocalSource>,
}

impl LocalSources {
    /// The list compiled into the app.
    pub fn bundled() -> Result<Self> {
        Self::parse(include_str!("../../local.toml"), Gazetteer::bundled())
    }

    pub fn parse(text: &str, gazetteer: &Gazetteer) -> Result<Self> {
        let file: LocalFile = toml::from_str(text).context("the local Source list is not valid TOML")?;
        let mut seen = HashSet::new();
        let mut sources = Vec::new();
        for source in file.source {
            if !seen.insert(source.id.clone()) {
                bail!("the local Source list has two Sources with the id `{}`", source.id);
            }
            if source.feeds.is_empty() {
                bail!("local Source `{}` has no feeds", source.id);
            }
            if source.statewide == source.miles.is_some() {
                bail!("local Source `{}` needs either `miles` or `statewide = true`, not both", source.id);
            }
            let Some(around) = gazetteer.named(&source.around) else {
                bail!("local Source `{}` is around `{}`, which is not a known town or city", source.id, source.around);
            };
            sources.push(Covering { around: around.clone(), source });
        }
        Ok(Self { sources })
    }

    pub fn all(&self) -> &[Covering] {
        &self.sources
    }

    /// The local Sources shown to someone at `place`.
    pub fn covering(&self, place: &Place) -> Vec<&Covering> {
        self.sources.iter().filter(|source| source.covers(place)).collect()
    }
}

/// Where the owner has said they are.
pub fn place<'a>(store: &Store, gazetteer: &'a Gazetteer) -> Result<Option<&'a Place>> {
    Ok(store.setting(PLACE_SETTING)?.and_then(|short| gazetteer.named(&short)))
}

/// Keeps where the owner is. `short` is a place as the gazetteer writes it: "Birmingham, AL".
pub fn set_place(store: &Store, gazetteer: &Gazetteer, short: &str) -> Result<()> {
    let Some(place) = gazetteer.named(short) else {
        bail!("{short} is not a town or city Bloodhound knows.");
    };
    store.set_setting(PLACE_SETTING, &place.short())
}

/// A nearby place an Article names.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    /// Whole miles from the owner; `None` for a county and for the owner's own place.
    pub miles: Option<u32>,
    /// Whether it is within [`CLOSE_MILES`], or is the county the owner is in.
    pub close: bool,
    away: f32,
}

/// Finds the names of the places around one place in the words of an Article.
pub struct Nearby {
    finder: Regex,
    places: HashMap<String, Named>,
}

impl Nearby {
    /// The places looked for: `place` itself, every town and city within
    /// [`NEAR_MILES`] that the Census Bureau counts people for, and the
    /// counties around. A settlement it counts no one for is left out: many
    /// share a name with an ordinary word ("Minor", "Concord").
    pub fn of(place: &Place, gazetteer: &Gazetteer) -> Nearby {
        let around = gazetteer.within(place, NEAR_MILES);
        let own_county = around.iter().find(|(near, _)| near.county).map(|(near, _)| near.name.clone());
        let mut places = HashMap::new();
        for (near, away) in around {
            let itself = near == place;
            if !itself && !near.county && near.people == 0 {
                continue;
            }
            let named = Named {
                name: near.name.clone(),
                miles: (!itself && !near.county).then_some(away.round() as u32),
                close: if near.county { own_county.as_ref() == Some(&near.name) } else { away <= CLOSE_MILES },
                away,
            };
            places.entry(near.name.clone()).or_insert(named);
        }
        // Longest first, so that "Mountain Brook" is not read as "Brook".
        let mut names: Vec<&String> = places.keys().collect();
        names.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        let any = names.iter().map(|name| regex::escape(name)).collect::<Vec<_>>().join("|");
        let finder = Regex::new(&format!(r"\b(?:{any})\b")).expect("place names make a valid pattern");
        Nearby { finder, places }
    }

    /// The nearest of the nearby places that `text` names, if it names any.
    pub fn named_in(&self, text: &str) -> Option<&Named> {
        self.finder
            .find_iter(text)
            .filter(|found| {
                // "Clay County" is a county elsewhere, not the town of Clay; "Blackmon-Moody" is a surname.
                !text[found.end()..].starts_with(" County") && !text[..found.start()].ends_with('-')
            })
            .filter_map(|found| self.places.get(found.as_str()))
            .min_by(|named, other| named.away.total_cmp(&other.away))
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlaceView {
    pub short: String,
    pub label: String,
}

impl From<&Place> for PlaceView {
    fn from(place: &Place) -> Self {
        PlaceView { short: place.short(), label: place.label() }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LocalArticleView {
    pub url: String,
    pub headline: String,
    pub summary: String,
    pub source_name: String,
    pub published_at: i64,
    pub named: Option<String>,
    pub miles: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LocalSourceView {
    pub name: String,
    /// Why its last fetch failed; `None` when it worked.
    pub problem: Option<String>,
}

/// What the Local screen shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LocalView {
    pub place: Option<PlaceView>,
    /// Articles that name the place, somewhere within `close_miles` of it or
    /// its county, and everything from the Sources about a patch that
    /// close; newest first.
    pub here: Vec<LocalArticleView>,
    /// The same for places and Sources further out, up to `miles`.
    pub near: Vec<LocalArticleView>,
    /// The other Articles from the Sources that cover the place.
    pub rest: Vec<LocalArticleView>,
    pub sources: Vec<LocalSourceView>,
    pub close_miles: u32,
    pub miles: u32,
    pub fetching: bool,
    pub updated_at: Option<i64>,
}

/// Where on the Local screen an Article goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ring {
    Here,
    Near,
    Rest,
}

/// What the last fetch of the local Sources came to. Kept in memory: it is
/// only of use while the app that fetched is open.
#[derive(Debug, Default, Clone)]
pub struct Fetched {
    pub at: Option<i64>,
    /// By local Source id: why a feed of its could not be fetched.
    pub problems: HashMap<String, String>,
}

pub fn view(
    store: &Store,
    sources: &LocalSources,
    gazetteer: &Gazetteer,
    fetched: &Fetched,
    fetching: bool,
    now: i64,
) -> Result<LocalView> {
    let mut view = LocalView {
        place: None,
        here: Vec::new(),
        near: Vec::new(),
        rest: Vec::new(),
        sources: Vec::new(),
        close_miles: CLOSE_MILES as u32,
        miles: NEAR_MILES as u32,
        fetching,
        updated_at: fetched.at,
    };
    let Some(place) = place(store, gazetteer)? else {
        return Ok(view);
    };
    view.place = Some(place.into());

    let shown = sources.covering(place);
    let covering: HashMap<&str, &Covering> = shown.iter().map(|source| (source.source.id.as_str(), *source)).collect();
    // An outlet with several entries, one for each city's pages, is named once.
    for source in &shown {
        let problem = fetched.problems.get(&source.source.id).cloned();
        match view.sources.iter_mut().find(|listed| listed.name == source.source.name) {
            Some(listed) => listed.problem = listed.problem.take().or(problem),
            None => view.sources.push(LocalSourceView { name: source.source.name.clone(), problem }),
        }
    }

    let nearby = Nearby::of(place, gazetteer);
    for article in store.local_articles_since(now - SHOWN_SECS)? {
        let Some(source) = covering.get(article.source_id.as_str()) else { continue };
        let (ring, shown) = sort(&article, source, place, &nearby);
        let list = match ring {
            Ring::Here => &mut view.here,
            Ring::Near => &mut view.near,
            Ring::Rest => &mut view.rest,
        };
        if list.len() < MOST {
            list.push(shown);
        }
    }
    Ok(view)
}

/// Says where an Article goes for someone at `place`, and what the screen shows for it.
fn sort(article: &StoredLocalArticle, source: &Covering, place: &Place, nearby: &Nearby) -> (Ring, LocalArticleView) {
    let named = nearby.named_in(&format!("{}. {}", article.headline, article.summary));
    let ring = match named {
        Some(named) if named.close => Ring::Here,
        Some(_) => Ring::Near,
        // It names no place, but its Source writes about one patch nearby.
        None if source.is_nearby_patch(place) => {
            if source.around.miles_to(place) <= CLOSE_MILES { Ring::Here } else { Ring::Near }
        }
        None => Ring::Rest,
    };
    let view = LocalArticleView {
        url: article.url.clone(),
        headline: article.headline.clone(),
        summary: article.summary.clone(),
        source_name: source.source.name.clone(),
        published_at: article.published_at,
        named: named.map(|named| named.name.clone()),
        miles: named.and_then(|named| named.miles),
    };
    (ring, view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::FetchedArticle;

    const NOW: i64 = 1_796_364_000;

    fn gazetteer() -> Gazetteer {
        Gazetteer::parse(
            "P\tAL\tChelsea\t33.3090\t-86.6351\t17293\n\
             P\tAL\tPelham\t33.3218\t-86.7422\t25396\n\
             P\tAL\tHoover\t33.3754\t-86.8064\t92435\n\
             P\tAL\tBirmingham\t33.5272\t-86.7970\t196357\n\
             P\tAL\tMountain Brook\t33.4871\t-86.7400\t22184\n\
             P\tAL\tBrook Highland\t33.4360\t-86.6830\t0\n\
             P\tAL\tClay\t33.7026\t-86.5997\t10291\n\
             P\tAL\tMontgomery\t32.3482\t-86.2668\t195818\n\
             P\tAL\tHuntsville\t34.7843\t-86.5390\t230402\n\
             P\tGA\tAtlanta\t33.7628\t-84.4220\t520070\n\
             C\tAL\tShelby County\t33.2669\t-86.6610\t0\n\
             C\tAL\tMadison County\t34.7631\t-86.5502\t0\n",
        )
    }

    const LIST: &str = r#"
        [[source]]
        id = "tv"
        name = "Birmingham TV"
        around = "Birmingham, AL"
        miles = 60
        feeds = ["https://tv.example/rss"]

        [[source]]
        id = "hoover-paper"
        name = "Hoover Paper"
        owner = "A small company"
        around = "Hoover, AL"
        miles = 10
        feeds = ["https://hoover.example/rss"]

        [[source]]
        id = "state"
        name = "State News"
        around = "Montgomery, AL"
        statewide = true
        feeds = ["https://state.example/rss", "https://state.example/politics/rss"]

        [[source]]
        id = "state-birmingham"
        name = "State News"
        around = "Birmingham, AL"
        miles = 40
        feeds = ["https://state.example/birmingham/rss"]

        [[source]]
        id = "chelsea-paper"
        name = "Chelsea Paper"
        around = "Chelsea, AL"
        miles = 12
        feeds = ["https://chelsea.example/rss"]

        [[source]]
        id = "rocket"
        name = "Huntsville TV"
        around = "Huntsville, AL"
        miles = 60
        feeds = ["https://rocket.example/rss"]
    "#;

    fn sources() -> LocalSources {
        LocalSources::parse(LIST, &gazetteer()).unwrap()
    }

    fn names(covering: Vec<&Covering>) -> Vec<&str> {
        covering.into_iter().map(|source| source.source.name.as_str()).collect()
    }

    fn add(store: &Store, source_id: &str, headline: &str, summary: &str, hours_ago: i64) {
        let article = FetchedArticle {
            source_id: source_id.to_string(),
            url: format!("https://example.com/{source_id}/{}", headline.replace(' ', "-")),
            headline: headline.to_string(),
            summary: summary.to_string(),
            byline: None,
            published_at: NOW - hours_ago * 3600,
        };
        assert!(store.add_local_article(&article, NOW).unwrap());
    }

    fn shown(store: &Store) -> LocalView {
        view(store, &sources(), &gazetteer(), &Fetched::default(), false, NOW).unwrap()
    }

    fn headlines(list: &[LocalArticleView]) -> Vec<&str> {
        list.iter().map(|article| article.headline.as_str()).collect()
    }

    #[test]
    fn the_bundled_list_reads_and_covers_a_town_near_birmingham() {
        let sources = LocalSources::bundled().unwrap();
        let chelsea = Gazetteer::bundled().named("Chelsea, AL").unwrap();
        let covering = names(sources.covering(chelsea));
        for expected in ["ABC 33/40", "WVTM 13", "WBRC FOX6", "AL.com", "280 Living", "Shelby County Reporter", "Hoover Sun", "The Daily Home"] {
            assert!(covering.contains(&expected), "{expected} should cover Chelsea");
        }
        assert!(!covering.contains(&"WKRG News 5"), "a Mobile station does not cover Chelsea");
    }

    #[test]
    fn a_source_is_shown_where_it_covers_and_where_it_is_centred_nearby() {
        let (all, sources) = (gazetteer(), sources());
        // Hoover is 11 miles from Chelsea: outside the paper's 10 miles, but a nearby town.
        assert_eq!(
            names(sources.covering(all.named("Chelsea, AL").unwrap())),
            ["Birmingham TV", "Hoover Paper", "State News", "State News", "Chelsea Paper"]
        );
        assert_eq!(names(sources.covering(all.named("Huntsville, AL").unwrap())), ["State News", "Huntsville TV"]);
        assert_eq!(names(sources.covering(all.named("Atlanta, GA").unwrap())), [] as [&str; 0]);
    }

    #[test]
    fn a_list_with_a_mistake_is_refused_with_the_reason() {
        let all = gazetteer();
        let problem = |text: &str| LocalSources::parse(text, &all).unwrap_err().to_string();
        let entry = |extra: &str| format!("[[source]]\nid = \"a\"\nname = \"A\"\nfeeds = [\"https://a.example\"]\n{extra}\n");
        assert!(problem(&entry("around = \"Nowhere, AL\"\nmiles = 5")).contains("not a known town or city"));
        assert!(problem(&entry("around = \"Hoover, AL\"")).contains("either `miles` or `statewide = true`"));
        assert!(problem(&entry("around = \"Hoover, AL\"\nmiles = 5\nstatewide = true")).contains("not both"));
        let twice = entry("around = \"Hoover, AL\"\nmiles = 5").repeat(2);
        assert!(problem(&twice).contains("two Sources with the id `a`"));
    }

    #[test]
    fn the_nearest_named_place_is_found_as_a_whole_name() {
        let all = gazetteer();
        let nearby = Nearby::of(all.named("Chelsea, AL").unwrap(), &all);
        let named = |text: &str| nearby.named_in(text).map(|named| (named.name.as_str(), named.miles, named.close));

        assert_eq!(named("Chelsea council approves new park"), Some(("Chelsea", None, true)));
        assert_eq!(named("Wreck closes I-65 in Pelham"), Some(("Pelham", Some(6), true)));
        assert_eq!(named("Birmingham and Pelham mayors meet"), Some(("Pelham", Some(6), true)));
        assert_eq!(named("Shelby County schools close Friday"), Some(("Shelby County", None, true)));
        assert_eq!(named("Mountain Brook tops state rankings"), Some(("Mountain Brook", Some(14), false)));
        assert_eq!(named("Birmingham police ask for help"), Some(("Birmingham", Some(18), false)));
        // Part of a longer word, a lower-case word, a far-off city, a settlement with no count of people.
        assert_eq!(named("Pelhamite wins award; a brook floods; Montgomery votes; Brook Highland fair"), None);
    }

    #[test]
    fn a_town_name_inside_another_name_is_not_the_town() {
        let all = gazetteer();
        let nearby = Nearby::of(all.named("Birmingham, AL").unwrap(), &all);
        let named = |text: &str| nearby.named_in(text).map(|named| named.name.as_str());
        assert_eq!(named("Clay council votes on sewer rates"), Some("Clay"));
        // Clay County is a county in the east of the state, a long way from the town of Clay.
        assert_eq!(named("Clay County woman charged"), None);
        assert_eq!(named("Blackmon-Clay award goes to researcher"), None);
        // A county that is nearby is still found by its own name.
        assert_eq!(named("Shelby County schools close Friday"), Some("Shelby County"));
    }

    #[test]
    fn articles_are_sorted_by_how_near_they_are_newest_first() {
        let store = Store::in_memory().unwrap();
        set_place(&store, &gazetteer(), "Chelsea, AL").unwrap();
        add(&store, "tv", "Storms cross central Alabama", "", 1);
        add(&store, "tv", "Pelham opens new fire station", "", 2);
        add(&store, "state", "Legislature passes budget", "Lawmakers from Shelby County led the debate.", 3);
        add(&store, "hoover-paper", "Library hosts holiday market", "", 4);
        add(&store, "rocket", "Chelsea rocket club visits Huntsville", "", 5);
        add(&store, "state-birmingham", "Birmingham council meets Tuesday", "", 6);
        add(&store, "chelsea-paper", "Students win national prize", "", 7);
        add(&store, "state", "An old story about Chelsea", "", 8 * 24);

        let view = shown(&store);
        assert_eq!(view.place.as_ref().unwrap().label, "Chelsea, Alabama");
        assert_eq!(
            headlines(&view.here),
            ["Pelham opens new fire station", "Legislature passes budget", "Students win national prize"]
        );
        assert_eq!(headlines(&view.near), ["Library hosts holiday market", "Birmingham council meets Tuesday"]);
        assert_eq!(headlines(&view.rest), ["Storms cross central Alabama"]);

        let about = |list: &[LocalArticleView]| -> Vec<(Option<String>, Option<u32>)> {
            list.iter().map(|article| (article.named.clone(), article.miles)).collect()
        };
        // An Article that names no place says none, even from a Source about one town.
        assert_eq!(
            about(&view.here),
            [(Some("Pelham".to_string()), Some(6)), (Some("Shelby County".to_string()), None), (None, None)]
        );
        assert_eq!(about(&view.near), [(None, None), (Some("Birmingham".to_string()), Some(18))]);
        assert_eq!(view.here[0].source_name, "Birmingham TV");
        assert_eq!((view.close_miles, view.miles), (10, 25));
        // An outlet listed once for the state and once for a city is one Source on the screen.
        let listed: Vec<&str> = view.sources.iter().map(|source| source.name.as_str()).collect();
        assert_eq!(listed, ["Birmingham TV", "Hoover Paper", "State News", "Chelsea Paper"]);
    }

    #[test]
    fn nothing_is_shown_until_a_place_is_typed_and_a_place_without_sources_says_so() {
        let store = Store::in_memory().unwrap();
        add(&store, "tv", "Pelham opens new fire station", "", 2);
        let view = shown(&store);
        assert_eq!((view.place.clone(), view.here.len(), view.near.len(), view.rest.len()), (None, 0, 0, 0));
        assert!(view.sources.is_empty());

        set_place(&store, &gazetteer(), "Atlanta, GA").unwrap();
        let view = shown(&store);
        assert_eq!(view.place.unwrap().short, "Atlanta, GA");
        assert_eq!((view.here.len(), view.near.len(), view.rest.len(), view.sources.len()), (0, 0, 0, 0));

        assert!(set_place(&store, &gazetteer(), "Atlantis, GA").is_err());
    }

    #[test]
    fn a_source_that_could_not_be_fetched_is_named_with_the_reason() {
        let store = Store::in_memory().unwrap();
        set_place(&store, &gazetteer(), "Chelsea, AL").unwrap();
        let fetched = Fetched { at: Some(NOW - 60), problems: HashMap::from([("tv".to_string(), "the site answered 403".to_string())]) };
        let view = view(&store, &sources(), &gazetteer(), &fetched, true, NOW).unwrap();
        let problems: Vec<(&str, Option<&str>)> =
            view.sources.iter().map(|source| (source.name.as_str(), source.problem.as_deref())).collect();
        assert_eq!(
            problems,
            [
                ("Birmingham TV", Some("the site answered 403")),
                ("Hoover Paper", None),
                ("State News", None),
                ("Chelsea Paper", None)
            ]
        );
        assert_eq!((view.fetching, view.updated_at), (true, Some(NOW - 60)));
    }
}
