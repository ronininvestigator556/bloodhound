//! The places of the United States that Local news knows: every town, city
//! and county the Census Bureau lists, with where it is.
//!
//! The list is bundled (`data/us-places.tsv`, made by
//! `scripts/make-us-places.py`), so finding a place calls no outside service
//! (see `docs/adr/0002`).

use std::sync::LazyLock;

/// A county counts as near when its middle is within this many times the
/// distance asked for: a county is wide, and its middle is further off than
/// its nearest town.
const COUNTY_STRETCH: f32 = 1.25;

const STATES: [(&str, &str); 52] = [
    ("AL", "Alabama"),
    ("AK", "Alaska"),
    ("AZ", "Arizona"),
    ("AR", "Arkansas"),
    ("CA", "California"),
    ("CO", "Colorado"),
    ("CT", "Connecticut"),
    ("DE", "Delaware"),
    ("DC", "District of Columbia"),
    ("FL", "Florida"),
    ("GA", "Georgia"),
    ("HI", "Hawaii"),
    ("ID", "Idaho"),
    ("IL", "Illinois"),
    ("IN", "Indiana"),
    ("IA", "Iowa"),
    ("KS", "Kansas"),
    ("KY", "Kentucky"),
    ("LA", "Louisiana"),
    ("ME", "Maine"),
    ("MD", "Maryland"),
    ("MA", "Massachusetts"),
    ("MI", "Michigan"),
    ("MN", "Minnesota"),
    ("MS", "Mississippi"),
    ("MO", "Missouri"),
    ("MT", "Montana"),
    ("NE", "Nebraska"),
    ("NV", "Nevada"),
    ("NH", "New Hampshire"),
    ("NJ", "New Jersey"),
    ("NM", "New Mexico"),
    ("NY", "New York"),
    ("NC", "North Carolina"),
    ("ND", "North Dakota"),
    ("OH", "Ohio"),
    ("OK", "Oklahoma"),
    ("OR", "Oregon"),
    ("PA", "Pennsylvania"),
    ("PR", "Puerto Rico"),
    ("RI", "Rhode Island"),
    ("SC", "South Carolina"),
    ("SD", "South Dakota"),
    ("TN", "Tennessee"),
    ("TX", "Texas"),
    ("UT", "Utah"),
    ("VT", "Vermont"),
    ("VA", "Virginia"),
    ("WA", "Washington"),
    ("WV", "West Virginia"),
    ("WI", "Wisconsin"),
    ("WY", "Wyoming"),
];

/// A state's name from its two-letter code.
pub fn state_name(code: &str) -> &str {
    STATES.iter().find(|(known, _)| *known == code).map_or(code, |(_, name)| name)
}

/// A town, city or county.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// The state's two-letter code.
    pub state: String,
    pub name: String,
    pub lat: f32,
    pub lon: f32,
    /// The Census Bureau's estimate; 0 for a county and for a place it gives none for.
    pub people: u32,
    pub county: bool,
}

impl Place {
    /// As a person reads it: "Chelsea, Alabama".
    pub fn label(&self) -> String {
        format!("{}, {}", self.name, state_name(&self.state))
    }

    /// As it is kept and written in `local.toml`: "Chelsea, AL".
    pub fn short(&self) -> String {
        format!("{}, {}", self.name, self.state)
    }

    pub fn miles_to(&self, other: &Place) -> f32 {
        let (lat, other_lat) = (self.lat.to_radians(), other.lat.to_radians());
        let across = (other.lon - self.lon).to_radians() * ((lat + other_lat) / 2.0).cos();
        let up = other_lat - lat;
        // Flat-earth distance: off by well under a mile at the distances Local news works at.
        3958.8 * (across * across + up * up).sqrt()
    }
}

pub struct Gazetteer {
    places: Vec<Place>,
}

static BUNDLED: LazyLock<Gazetteer> = LazyLock::new(|| Gazetteer::parse(include_str!("../data/us-places.tsv")));

impl Gazetteer {
    pub fn bundled() -> &'static Gazetteer {
        &BUNDLED
    }

    /// Reads the list: one place per line, as kind, state, name, latitude,
    /// longitude and population, with tabs between. A line that does not
    /// read is left out.
    pub fn parse(text: &str) -> Gazetteer {
        let places = text
            .lines()
            .filter_map(|line| {
                let mut cells = line.split('\t');
                let county = cells.next()? == "C";
                Some(Place {
                    state: cells.next()?.to_string(),
                    name: cells.next()?.to_string(),
                    lat: cells.next()?.parse().ok()?,
                    lon: cells.next()?.parse().ok()?,
                    people: cells.next()?.trim().parse().ok()?,
                    county,
                })
            })
            .collect();
        Gazetteer { places }
    }

    /// The town or city written as "Chelsea, AL".
    pub fn named(&self, short: &str) -> Option<&Place> {
        let (name, state) = short.rsplit_once(',')?;
        let (name, state) = (name.trim(), state.trim());
        self.places.iter().find(|place| !place.county && place.state == state && place.name == name)
    }

    /// The towns and cities a person may mean by what they have typed so
    /// far, likeliest first. They may type a state after the name, as its
    /// code or its name, with or without a comma: "chelsea", "chelsea, al",
    /// "chelsea alabama".
    pub fn suggest(&self, typed: &str, limit: usize) -> Vec<&Place> {
        let typed = typed.trim().to_lowercase();
        if typed.is_empty() {
            return Vec::new();
        }
        // Every way of reading the words as a name and, perhaps, a state.
        let mut readings: Vec<(String, Option<String>)> = Vec::new();
        match typed.split_once(',') {
            Some((name, state)) => {
                let state = state.trim();
                readings.push((name.trim().to_string(), (!state.is_empty()).then(|| state.to_string())));
            }
            None => {
                readings.push((typed.clone(), None));
                let words: Vec<&str> = typed.split_whitespace().collect();
                for cut in 1..words.len() {
                    readings.push((words[..cut].join(" "), Some(words[cut..].join(" "))));
                }
            }
        }

        let mut found: Vec<(bool, &Place)> = Vec::new();
        for place in self.places.iter().filter(|place| !place.county) {
            let name = place.name.to_lowercase();
            let fits = readings.iter().any(|(wanted, state)| {
                name.starts_with(wanted.as_str()) && state.as_deref().is_none_or(|state| in_state(place, state))
            });
            if fits {
                let exact = readings.iter().any(|(wanted, _)| *wanted == name);
                found.push((exact, place));
            }
        }
        found.sort_by(|(exact, place), (other_exact, other)| {
            other_exact.cmp(exact).then(other.people.cmp(&place.people)).then(place.name.cmp(&other.name))
        });
        found.into_iter().take(limit).map(|(_, place)| place).collect()
    }

    /// The towns, cities and counties within `miles` of `centre`, nearest
    /// first, with how far each is. `centre` itself comes first, and the
    /// county it sits nearest the middle of is always among them.
    pub fn within(&self, centre: &Place, miles: f32) -> Vec<(&Place, f32)> {
        let mut near: Vec<(&Place, f32)> = Vec::new();
        let mut home_county: Option<(&Place, f32)> = None;
        for place in &self.places {
            // A degree of latitude is about 69 miles; this skips nearly every place cheaply.
            if (place.lat - centre.lat).abs() * 69.0 > miles * COUNTY_STRETCH + 60.0 {
                continue;
            }
            let away = centre.miles_to(place);
            if place.county {
                if place.state == centre.state && home_county.is_none_or(|(_, nearest)| away < nearest) {
                    home_county = Some((place, away));
                }
                if away <= miles * COUNTY_STRETCH {
                    near.push((place, away));
                }
            } else if away <= miles {
                near.push((place, away));
            }
        }
        if let Some((county, away)) = home_county
            && !near.iter().any(|(place, _)| std::ptr::eq(*place, county))
        {
            near.push((county, away));
        }
        near.sort_by(|(_, away), (_, other)| away.total_cmp(other));
        near
    }
}

/// Whether `typed`, in lower case, can be the start of the place's state: its code or its name.
fn in_state(place: &Place, typed: &str) -> bool {
    place.state.to_lowercase() == typed || state_name(&place.state).to_lowercase().starts_with(typed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> Gazetteer {
        Gazetteer::parse(
            "P\tAL\tChelsea\t33.3090\t-86.6351\t17293\n\
             P\tAL\tPelham\t33.3218\t-86.7422\t25396\n\
             P\tAL\tBirmingham\t33.5272\t-86.7970\t196357\n\
             P\tAL\tMobile\t30.6684\t-88.1002\t182595\n\
             P\tAL\tChelsea Heights\t33.4000\t-86.7000\t0\n\
             P\tMA\tChelsea\t42.3959\t-71.0325\t38319\n\
             P\tMI\tBirmingham\t42.5447\t-83.2166\t21728\n\
             P\tNY\tNew York\t40.6943\t-73.9249\t8478072\n\
             P\tNM\tNewkirk\t35.0000\t-104.0000\t7\n\
             C\tAL\tShelby County\t33.2669\t-86.6610\t0\n\
             C\tAL\tJefferson County\t33.5500\t-86.9000\t0\n\
             C\tAL\tMobile County\t30.6800\t-88.2000\t0\n\
             not a place\n",
        )
    }

    fn names(places: Vec<&Place>) -> Vec<String> {
        places.into_iter().map(Place::short).collect()
    }

    #[test]
    fn the_bundled_list_holds_a_small_town_and_every_state() {
        let all = Gazetteer::bundled();
        let chelsea = all.named("Chelsea, AL").expect("Chelsea, Alabama is in the list");
        assert_eq!(chelsea.label(), "Chelsea, Alabama");
        assert!(chelsea.people > 10_000);
        assert!(all.places.len() > 30_000);
        for (code, _) in STATES {
            assert!(all.places.iter().any(|place| place.state == code), "no places in {code}");
        }
    }

    #[test]
    fn typing_the_start_of_a_name_offers_the_largest_places_first_with_an_exact_name_ahead() {
        let all = small();
        assert_eq!(names(all.suggest("Chel", 8)), ["Chelsea, MA", "Chelsea, AL", "Chelsea Heights, AL"]);
        assert_eq!(names(all.suggest("birmingham", 8)), ["Birmingham, AL", "Birmingham, MI"]);
        assert_eq!(names(all.suggest("new", 8)), ["New York, NY", "Newkirk, NM"]);
        assert_eq!(names(all.suggest("  ", 8)), [] as [&str; 0]);
        assert_eq!(all.suggest("b", 1).len(), 1);
    }

    #[test]
    fn a_state_can_be_typed_after_the_name_with_or_without_a_comma() {
        let all = small();
        assert_eq!(names(all.suggest("chelsea, al", 8)), ["Chelsea, AL", "Chelsea Heights, AL"]);
        assert_eq!(names(all.suggest("Chelsea, Alab", 8)), ["Chelsea, AL", "Chelsea Heights, AL"]);
        assert_eq!(names(all.suggest("chelsea alabama", 8)), ["Chelsea, AL", "Chelsea Heights, AL"]);
        assert_eq!(names(all.suggest("chelsea ma", 8)), ["Chelsea, MA"]);
        assert_eq!(names(all.suggest("chelsea,", 8)), ["Chelsea, MA", "Chelsea, AL", "Chelsea Heights, AL"]);
        // "new y" is a name, not a place called "New" in a state starting with Y.
        assert_eq!(names(all.suggest("new y", 8)), ["New York, NY"]);
        assert_eq!(names(all.suggest("new york ny", 8)), ["New York, NY"]);
    }

    #[test]
    fn a_county_is_never_offered_as_where_someone_is() {
        assert_eq!(names(small().suggest("Shelby", 8)), [] as [&str; 0]);
        assert_eq!(names(small().suggest("mobile", 8)), ["Mobile, AL"]);
    }

    #[test]
    fn places_nearby_come_nearest_first_with_their_distance() {
        let all = small();
        let chelsea = all.named("Chelsea, AL").unwrap();
        let near = all.within(chelsea, 25.0);
        let listed: Vec<(&str, f32)> = near.iter().map(|(place, away)| (place.name.as_str(), away.round())).collect();
        assert_eq!(
            listed,
            [
                ("Chelsea", 0.0),
                ("Shelby County", 3.0),
                ("Pelham", 6.0),
                ("Chelsea Heights", 7.0),
                ("Birmingham", 18.0),
                ("Jefferson County", 23.0)
            ]
        );
    }

    #[test]
    fn the_county_a_place_sits_in_is_near_however_small_the_distance_asked_for() {
        let all = small();
        let mobile = all.named("Mobile, AL").unwrap();
        let near: Vec<&str> = all.within(mobile, 1.0).into_iter().map(|(place, _)| place.name.as_str()).collect();
        assert_eq!(near, ["Mobile", "Mobile County"]);
    }

    #[test]
    fn a_place_is_found_by_its_short_form_and_only_in_its_own_state() {
        let all = small();
        assert_eq!(all.named("Chelsea, MA").unwrap().people, 38319);
        assert!(all.named("Chelsea, TX").is_none());
        assert!(all.named("Chelsea").is_none());
        assert!(all.named("Shelby County, AL").is_none());
    }
}
