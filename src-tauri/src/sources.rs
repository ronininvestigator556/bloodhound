//! The Source list: every Source, its base facts and its Perspective.
//!
//! The list is a file a person writes (`sources.toml` at the repo root) and is
//! compiled into the app. Nothing here, or anywhere else, assigns or changes a
//! Perspective at run time. See `docs/adr/0001`.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// The grouping Wires sit in. It stands alongside the Blocs and is not one.
pub const WIRES: &str = "wires";

/// A Bloc as the interface shows it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Bloc {
    pub id: &'static str,
    pub name: &'static str,
    /// Short label for the column above the coverage bar.
    pub code: &'static str,
}

/// The twelve starting Blocs, in the fixed order the coverage bar shows them.
pub const BLOCS: [Bloc; 12] = [
    Bloc { id: "united-states", name: "United States", code: "US" },
    Bloc { id: "europe", name: "Europe", code: "EU" },
    Bloc { id: "russia", name: "Russia", code: "RU" },
    Bloc { id: "ukraine", name: "Ukraine", code: "UA" },
    Bloc { id: "china", name: "China", code: "CN" },
    Bloc { id: "israel", name: "Israel", code: "IL" },
    Bloc { id: "iran", name: "Iran", code: "IR" },
    Bloc { id: "qatar-backed", name: "Qatar-backed", code: "QA" },
    Bloc { id: "saudi-uae-backed", name: "Saudi and UAE-backed", code: "SA" },
    Bloc { id: "india", name: "India", code: "IN" },
    Bloc { id: "asia-pacific", name: "Asia-Pacific", code: "AP" },
    Bloc { id: "rest-of-world", name: "Rest of world", code: "RW" },
];

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub country: String,
    pub funder: String,
    /// A Bloc id, or [`WIRES`].
    pub bloc: String,
    pub state_affiliated: bool,
    #[serde(default)]
    pub feeds: Vec<String>,
    /// For a Wire: the names other Sources use when crediting its copy.
    #[serde(default)]
    pub credits: Vec<String>,
}

impl Source {
    pub fn is_wire(&self) -> bool {
        self.bloc == WIRES
    }
}

#[derive(Debug, Clone)]
pub struct SourceList {
    sources: Vec<Source>,
}

#[derive(Deserialize)]
struct SourceFile {
    source: Vec<Source>,
}

impl SourceList {
    /// The list compiled into the app.
    pub fn bundled() -> Result<Self> {
        Self::parse(include_str!("../../sources.toml"))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let file: SourceFile = toml::from_str(text).context("the Source list is not valid TOML")?;
        let mut seen = HashSet::new();
        for source in &file.source {
            if !seen.insert(source.id.as_str()) {
                bail!("the Source list has two Sources with the id `{}`", source.id);
            }
            let known_bloc = source.is_wire() || BLOCS.iter().any(|bloc| bloc.id == source.bloc);
            if !known_bloc {
                bail!("Source `{}` names an unknown Bloc `{}`", source.id, source.bloc);
            }
            if source.is_wire() && source.credits.is_empty() {
                bail!("Wire `{}` needs at least one name under `credits`", source.id);
            }
            if !source.is_wire() && source.feeds.is_empty() {
                bail!("Source `{}` has no feeds", source.id);
            }
        }
        Ok(Self { sources: file.source })
    }

    pub fn all(&self) -> &[Source] {
        &self.sources
    }

    pub fn get(&self, id: &str) -> Option<&Source> {
        self.sources.iter().find(|source| source.id == id)
    }

    pub fn wires(&self) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(|source| source.is_wire())
    }

    pub fn is_wire(&self, id: &str) -> bool {
        self.get(id).is_some_and(Source::is_wire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_source_list_is_valid() {
        let list = SourceList::bundled().expect("sources.toml should load");
        assert!(list.all().len() >= 20);
        assert_eq!(list.wires().count(), 3);
    }

    #[test]
    fn every_bloc_has_at_least_one_source() {
        let list = SourceList::bundled().unwrap();
        for bloc in BLOCS {
            assert!(
                list.all().iter().any(|source| source.bloc == bloc.id),
                "no Source in Bloc {}",
                bloc.name
            );
        }
    }

    #[test]
    fn an_unknown_bloc_is_rejected() {
        let text = r#"
            [[source]]
            id = "x"
            name = "X"
            country = "Nowhere"
            funder = "Nobody"
            bloc = "atlantis"
            state_affiliated = false
            feeds = ["https://example.com/feed"]
        "#;
        let error = SourceList::parse(text).unwrap_err().to_string();
        assert!(error.contains("unknown Bloc"), "{error}");
    }
}
