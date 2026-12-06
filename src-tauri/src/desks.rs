//! Desks: where in the world a Story happens. A Story sits at a Desk when
//! its Articles' headlines name that Desk's places (`places.toml`). This
//! reads what the Story is about; the Blocs of the Sources covering it play
//! no part. "Desk" is a working word the owner has yet to confirm.

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// A Story sits at a Desk when at least this share of its headlines name
/// one of the Desk's places.
const SHARE: f32 = 0.3;
/// A name this short must match its capitals: "US" is not "us".
const EXACT_UP_TO: usize = 3;

/// A Desk as the interface shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Desk {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize)]
struct File {
    desk: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    name: String,
    names: Vec<String>,
    #[serde(default)]
    takes_in: Vec<String>,
}

struct Filed {
    desk: Desk,
    /// Finds any of the Desk's names in a headline.
    names: Vec<Regex>,
    /// Positions of the Desks whose Stories also sit at this one.
    takes_in: Vec<usize>,
}

/// Every Desk and the names that put a Story there.
pub struct Desks {
    desks: Vec<Filed>,
}

/// One pattern for a set of names, each matched as whole words.
fn pattern(names: &[&String], whatever_the_capitals: bool) -> Result<Option<Regex>> {
    if names.is_empty() {
        return Ok(None);
    }
    let any = names.iter().map(|name| regex::escape(name.trim())).collect::<Vec<_>>().join("|");
    let flag = if whatever_the_capitals { "(?i)" } else { "" };
    // A letter or digit on either side means the name is part of another word.
    let pattern = format!(r"{flag}(?:^|[^\p{{L}}\p{{N}}])(?:{any})(?:$|[^\p{{L}}\p{{N}}])");
    Ok(Some(Regex::new(&pattern).context("a name in places.toml could not be matched")?))
}

impl Desks {
    /// The Desks built into the app.
    pub fn bundled() -> &'static Desks {
        static BUNDLED: LazyLock<Desks> =
            LazyLock::new(|| Desks::parse(include_str!("../../places.toml")).expect("places.toml is checked by a test"));
        &BUNDLED
    }

    pub fn parse(text: &str) -> Result<Self> {
        let file: File = toml::from_str(text).context("places.toml could not be read")?;
        let position = |id: &str| file.desk.iter().position(|entry| entry.id == id);
        let mut desks = Vec::new();
        for (at, entry) in file.desk.iter().enumerate() {
            if position(&entry.id) != Some(at) {
                bail!("places.toml lists the Desk {} twice", entry.id);
            }
            if entry.names.iter().any(|name| name.trim().is_empty()) {
                bail!("the Desk {} has an empty name", entry.id);
            }
            let (exact, loose): (Vec<&String>, Vec<&String>) =
                entry.names.iter().partition(|name| name.trim().chars().count() <= EXACT_UP_TO);
            let takes_in = entry
                .takes_in
                .iter()
                .map(|id| position(id).with_context(|| format!("the Desk {} takes in {id}, which is not a Desk", entry.id)))
                .collect::<Result<Vec<_>>>()?;
            desks.push(Filed {
                desk: Desk { id: entry.id.clone(), name: entry.name.clone() },
                names: [pattern(&exact, false)?, pattern(&loose, true)?].into_iter().flatten().collect(),
                takes_in,
            });
        }
        Ok(Self { desks })
    }

    /// The Desks, in the order the interface lists them.
    pub fn all(&self) -> Vec<Desk> {
        self.desks.iter().map(|filed| filed.desk.clone()).collect()
    }

    /// The ids of the Desks a Story with these headlines sits at, in the Desks' own order.
    pub fn file<'a>(&self, headlines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let headlines: Vec<&str> = headlines.into_iter().collect();
        if headlines.is_empty() {
            return Vec::new();
        }
        let needed = (headlines.len() as f32 * SHARE).ceil().max(1.0) as usize;
        let mut sits: Vec<bool> = self
            .desks
            .iter()
            .map(|filed| {
                let naming = headlines.iter().filter(|headline| filed.names.iter().any(|names| names.is_match(headline)));
                naming.count() >= needed
            })
            .collect();
        for (at, filed) in self.desks.iter().enumerate() {
            if filed.takes_in.iter().any(|&other| sits[other]) {
                sits[at] = true;
            }
        }
        self.desks.iter().zip(sits).filter(|(_, sits)| *sits).map(|(filed, _)| filed.desk.id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: &str = r#"
        [[desk]]
        id = "world"
        name = "World"
        takes_in = ["middle-east"]
        names = ["UN", "Brazil"]

        [[desk]]
        id = "us"
        name = "US"
        names = ["US", "U.S.", "Washington", "White House"]

        [[desk]]
        id = "middle-east"
        name = "Middle East"
        names = ["Iran", "Iranian", "Strait of Hormuz"]
    "#;

    fn file(headlines: &[&str]) -> Vec<String> {
        Desks::parse(PLACES).unwrap().file(headlines.iter().copied())
    }

    #[test]
    fn the_bundled_places_can_be_read() {
        let desks = Desks::bundled().all();
        assert_eq!(desks.first().map(|desk| desk.name.as_str()), Some("World"));
        assert!(desks.len() >= 7);
    }

    #[test]
    fn a_story_sits_at_the_desk_whose_places_its_headlines_name() {
        assert_eq!(file(&["White House weighs new chip rules", "Chip rules: what Washington wants"]), ["us"]);
    }

    #[test]
    fn a_story_about_two_places_sits_at_both_and_abroad_is_also_world() {
        assert_eq!(file(&["U.S. jet goes down near Iran", "Iranian army says US jet was lost"]), ["world", "us", "middle-east"]);
    }

    #[test]
    fn a_short_name_must_match_its_capitals() {
        assert!(file(&["Regulators tell us what comes next for banks"]).is_empty());
        assert_eq!(file(&["US regulators set out what comes next for banks"]), ["us"]);
    }

    #[test]
    fn a_name_inside_another_word_does_not_count() {
        assert!(file(&["Uranium prices climb as miners cut output"]).is_empty());
        assert_eq!(file(&["Iran's uranium stockpile grows, watchdog says"]), ["world", "middle-east"]);
    }

    #[test]
    fn one_passing_mention_among_many_headlines_is_not_enough() {
        let headlines = [
            "Chipmaker delays its quarterly report",
            "Chipmaker shares fall after report delay",
            "Why the chipmaker's delay matters",
            "Chipmaker delay rattles suppliers in Brazil",
        ];
        assert!(file(&headlines).is_empty());
    }

    #[test]
    fn a_story_whose_headlines_name_no_place_sits_at_no_desk() {
        assert!(file(&["Bitcoin slides below $60,000"]).is_empty());
        assert!(file(&[]).is_empty());
    }

    #[test]
    fn a_desk_that_takes_in_an_unknown_desk_is_rejected() {
        let bad = PLACES.replace(r#"takes_in = ["middle-east"]"#, r#"takes_in = ["atlantis"]"#);
        assert!(Desks::parse(&bad).is_err());
    }
}
