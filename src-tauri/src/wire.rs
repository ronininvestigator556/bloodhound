//! Wire copy collapsing.
//!
//! An Article republished from a Wire counts once, as the Wire's Article,
//! however many Sources carry it. Two things are decided here:
//!
//! 1. Which Wire, if any, an Article is copy of ([`credited_wire`] reads the
//!    credit; [`Collapser`] also catches uncredited copy by its headline).
//! 2. Which Article stands as the Wire's own for that piece, so every copy can
//!    point at it. Where the Wire's own Article was never fetched (AFP has no
//!    feed), the first copy seen stands in for it.

use crate::sources::Source;
use crate::text;
use regex::Regex;
use std::sync::LazyLock;

/// Words that may sit beside a Wire's name in a byline without making the
/// Article the carrying Source's own work.
const BYLINE_FILLER: [&str; 12] = [
    "by", "the", "and", "staff", "news", "agency", "agencies", "wire", "wires", "service", "from", "via",
];

static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}@.]+").unwrap());

/// The Wire an Article is credited to, if its byline or dateline says it is
/// Wire copy.
///
/// A byline counts only when it names nothing but Wires: "Reuters" and
/// "By The Associated Press" are Wire copy, "AFP and ToI Staff" is not,
/// because the carrying Source added its own reporting. A dateline counts
/// when the summary opens in the Wire's house style, as in
/// "KYIV, Dec 4 (Reuters) - ...".
pub fn credited_wire<'a>(byline: Option<&str>, summary: &str, wires: &[&'a Source]) -> Option<&'a str> {
    byline
        .and_then(|byline| wire_in_byline(byline, wires))
        .or_else(|| wire_in_dateline(summary, wires))
}

fn wire_in_byline<'a>(byline: &str, wires: &[&'a Source]) -> Option<&'a str> {
    // Longest names first, so "Associated Press" is taken before "AP".
    let mut names: Vec<(&str, &'a str)> = wires
        .iter()
        .flat_map(|wire| wire.credits.iter().map(move |credit| (credit.as_str(), wire.id.as_str())))
        .collect();
    names.sort_by_key(|(credit, _)| std::cmp::Reverse(credit.len()));

    let mut rest = format!(" {} ", NOT_WORD.replace_all(byline, " "));
    let mut found: Option<(usize, &'a str)> = None;
    for (credit, wire_id) in names {
        let needle = format!(" {} ", NOT_WORD.replace_all(credit, " ").trim());
        // Short all-capital names ("AP") must match exactly; "Ap" is a first name.
        // (Lower-casing is skipped where it would shift byte positions.)
        let lowered = rest.to_lowercase();
        let position = if credit.len() <= 3 || lowered.len() != rest.len() {
            rest.find(&needle)
        } else {
            lowered.find(&needle.to_lowercase())
        };
        if let Some(position) = position {
            if found.is_none_or(|(earliest, _)| position < earliest) {
                found = Some((position, wire_id));
            }
            rest.replace_range(position..position + needle.len(), "  ");
        }
    }
    let (_, wire_id) = found?;

    let only_wires = rest
        .split_whitespace()
        .all(|word| word.contains('@') || BYLINE_FILLER.contains(&word.to_lowercase().as_str()));
    only_wires.then_some(wire_id)
}

fn wire_in_dateline<'a>(summary: &str, wires: &[&'a Source]) -> Option<&'a str> {
    let opening: String = summary.chars().take(160).collect();
    for wire in wires {
        for credit in &wire.credits {
            for name in [credit.clone(), credit.to_uppercase()] {
                let marker = format!("({name})");
                if let Some(position) = opening.find(&marker) {
                    let after = opening[position + marker.len()..].trim_start();
                    if after.starts_with(['-', '–', '—', ':']) {
                        return Some(&wire.id);
                    }
                }
            }
        }
    }
    None
}

/// Whether two headlines are the same piece: at least four words each and
/// four fifths of their words shared.
pub fn same_piece(headline: &str, other: &str) -> bool {
    let a = text::words(headline);
    let b = text::words(other);
    if a.len() < 4 || b.len() < 4 {
        return false;
    }
    let shared = a.intersection(&b).count() as f32;
    let all = a.union(&b).count() as f32;
    shared / all >= 0.8
}

/// An Article as the [`Collapser`] sees it.
#[derive(Debug, Clone)]
pub struct Incoming<'a> {
    pub id: i64,
    pub headline: &'a str,
    pub published_at: i64,
    /// Set when the Article comes from a Wire's own feed.
    pub own_wire: Option<&'a str>,
    /// Set when the Article is credited to a Wire; see [`credited_wire`].
    pub credited: Option<&'a str>,
}

/// A decision about one Article: it is copy of `wire_id`, and `copy_of` is
/// the Article that stands as the Wire's own (`None` when this Article is the
/// stand-in itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marking {
    pub article_id: i64,
    pub wire_id: String,
    pub copy_of: Option<i64>,
}

/// One piece of Wire reporting and the Article standing as the Wire's own.
#[derive(Debug)]
struct Piece {
    article_id: i64,
    wire_id: String,
    headline: String,
    published_at: i64,
    /// False while a credited copy stands in for a Wire Article never fetched.
    is_own: bool,
    copies: Vec<i64>,
}

#[derive(Debug)]
struct Uncredited {
    article_id: i64,
    headline: String,
    published_at: i64,
}

/// Collapses Wire copy as Articles arrive. Feed it every Article in the
/// window, oldest first; it answers with the markings to record.
#[derive(Debug)]
pub struct Collapser {
    window_secs: i64,
    pieces: Vec<Piece>,
    uncredited: Vec<Uncredited>,
}

impl Collapser {
    /// `window_secs` is how far apart two Articles may be published and still
    /// be the same piece.
    pub fn new(window_secs: i64) -> Self {
        Self { window_secs, pieces: Vec::new(), uncredited: Vec::new() }
    }

    pub fn admit(&mut self, article: Incoming) -> Vec<Marking> {
        if let Some(wire_id) = article.own_wire {
            return self.admit_own(&article, wire_id);
        }
        if let Some(wire_id) = article.credited {
            return self.admit_credited(&article, wire_id);
        }
        self.admit_uncredited(&article)
    }

    /// The Wire's own Article. It takes over from any stand-in, and claims
    /// uncredited Articles already seen under the same headline.
    fn admit_own(&mut self, article: &Incoming, wire_id: &str) -> Vec<Marking> {
        let mut markings = Vec::new();
        let mut copies = Vec::new();

        let window = self.window_secs;
        let (matching, kept): (Vec<Piece>, Vec<Piece>) = std::mem::take(&mut self.pieces).into_iter().partition(|piece| {
            !piece.is_own
                && piece.wire_id == wire_id
                && (piece.published_at - article.published_at).abs() <= window
                && same_piece(&piece.headline, article.headline)
        });
        self.pieces = kept;
        for stand_in in matching {
            copies.push(stand_in.article_id);
            copies.extend(stand_in.copies);
        }

        let (claimed, kept): (Vec<Uncredited>, Vec<Uncredited>) =
            std::mem::take(&mut self.uncredited).into_iter().partition(|other| {
                (other.published_at - article.published_at).abs() <= window
                    && same_piece(&other.headline, article.headline)
            });
        self.uncredited = kept;
        copies.extend(claimed.into_iter().map(|other| other.article_id));

        for &copy in &copies {
            markings.push(Marking { article_id: copy, wire_id: wire_id.to_string(), copy_of: Some(article.id) });
        }
        self.pieces.push(Piece {
            article_id: article.id,
            wire_id: wire_id.to_string(),
            headline: article.headline.to_string(),
            published_at: article.published_at,
            is_own: true,
            copies,
        });
        markings
    }

    fn admit_credited(&mut self, article: &Incoming, wire_id: &str) -> Vec<Marking> {
        let window = self.window_secs;
        let existing = self.pieces.iter_mut().find(|piece| {
            piece.wire_id == wire_id
                && (piece.published_at - article.published_at).abs() <= window
                && same_piece(&piece.headline, article.headline)
        });
        let copy_of = match existing {
            Some(piece) => {
                piece.copies.push(article.id);
                Some(piece.article_id)
            }
            None => {
                self.pieces.push(Piece {
                    article_id: article.id,
                    wire_id: wire_id.to_string(),
                    headline: article.headline.to_string(),
                    published_at: article.published_at,
                    is_own: false,
                    copies: Vec::new(),
                });
                None
            }
        };
        vec![Marking { article_id: article.id, wire_id: wire_id.to_string(), copy_of }]
    }

    fn admit_uncredited(&mut self, article: &Incoming) -> Vec<Marking> {
        let window = self.window_secs;
        let existing = self.pieces.iter_mut().find(|piece| {
            (piece.published_at - article.published_at).abs() <= window
                && same_piece(&piece.headline, article.headline)
        });
        match existing {
            Some(piece) => {
                piece.copies.push(article.id);
                vec![Marking {
                    article_id: article.id,
                    wire_id: piece.wire_id.clone(),
                    copy_of: Some(piece.article_id),
                }]
            }
            None => {
                self.uncredited.push(Uncredited {
                    article_id: article.id,
                    headline: article.headline.to_string(),
                    published_at: article.published_at,
                });
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;
    const OIL: &str = "Oil extends decline as rising US supply offsets Middle East disruptions";

    fn wire(id: &str, credits: &[&str]) -> Source {
        Source {
            id: id.to_string(),
            name: id.to_string(),
            country: String::new(),
            funder: String::new(),
            bloc: "wires".to_string(),
            state_affiliated: false,
            lean: None,
            stances: Default::default(),
            feeds: Vec::new(),
            credits: credits.iter().map(|credit| credit.to_string()).collect(),
        }
    }

    fn credited(byline: Option<&str>, summary: &str) -> Option<String> {
        let reuters = wire("reuters", &["Reuters"]);
        let ap = wire("ap", &["Associated Press", "AP"]);
        let afp = wire("afp", &["AFP", "Agence France-Presse"]);
        credited_wire(byline, summary, &[&reuters, &ap, &afp]).map(str::to_string)
    }

    fn article<'a>(id: i64, headline: &'a str, at: i64) -> Incoming<'a> {
        Incoming { id, headline, published_at: at, own_wire: None, credited: None }
    }

    #[test]
    fn a_byline_naming_only_a_wire_is_wire_copy() {
        assert_eq!(credited(Some("Reuters"), ""), Some("reuters".into()));
        assert_eq!(credited(Some("By The Associated Press"), ""), Some("ap".into()));
        assert_eq!(credited(Some("Agence France-Presse"), ""), Some("afp".into()));
        assert_eq!(credited(Some("AP"), ""), Some("ap".into()));
    }

    #[test]
    fn a_byline_in_the_form_feeds_use_for_email_authors_is_wire_copy() {
        assert_eq!(credited(Some("none@none.com (AFP)"), ""), Some("afp".into()));
    }

    #[test]
    fn a_byline_shared_with_the_sources_own_staff_is_not_wire_copy() {
        assert_eq!(credited(Some("AFP and ToI Staff"), ""), None);
        assert_eq!(credited(Some("Jane Doe and Reuters"), ""), None);
    }

    #[test]
    fn a_reporters_name_is_not_mistaken_for_a_wire() {
        assert_eq!(credited(Some("Ap Dijksterhuis"), ""), None);
        assert_eq!(credited(Some("Patrick Wintour"), ""), None);
        assert_eq!(credited(None, "A summary that mentions Reuters in passing."), None);
    }

    #[test]
    fn two_wires_in_one_byline_credit_the_first_named() {
        assert_eq!(credited(Some("Reuters and AFP"), ""), Some("reuters".into()));
    }

    #[test]
    fn a_wire_dateline_opening_the_summary_is_wire_copy() {
        assert_eq!(
            credited(None, "KYIV, Dec 4 (Reuters) - Russian strikes killed at least eight people"),
            Some("reuters".into())
        );
        assert_eq!(credited(None, "WASHINGTON (AP) — The Senate voted on Thursday"), Some("ap".into()));
    }

    #[test]
    fn a_wire_named_in_brackets_without_a_dateline_is_not_wire_copy() {
        assert_eq!(credited(None, "The president (AP) spoke at length about trade"), None);
    }

    #[test]
    fn headlines_differing_only_in_punctuation_and_case_are_the_same_piece() {
        assert!(same_piece(OIL, "Oil extends decline, as rising US supply offsets Middle-East disruptions"));
        assert!(same_piece(OIL, &OIL.to_uppercase()));
    }

    #[test]
    fn different_headlines_about_the_same_event_are_not_the_same_piece() {
        assert!(!same_piece(OIL, "Oil prices fall for a third day on US supply glut"));
    }

    #[test]
    fn very_short_headlines_are_never_the_same_piece() {
        assert!(!same_piece("Markets wrap", "Markets wrap"));
    }

    #[test]
    fn credited_copy_points_at_the_wires_own_article() {
        let mut collapser = Collapser::new(48 * HOUR);
        let own = Incoming { own_wire: Some("reuters"), ..article(1, OIL, 0) };
        assert_eq!(collapser.admit(own), vec![]);

        let copy = Incoming { credited: Some("reuters"), ..article(2, OIL, HOUR) };
        assert_eq!(
            collapser.admit(copy),
            vec![Marking { article_id: 2, wire_id: "reuters".into(), copy_of: Some(1) }]
        );
    }

    #[test]
    fn thirty_sources_carrying_one_piece_all_point_at_the_one_article() {
        let mut collapser = Collapser::new(48 * HOUR);
        collapser.admit(Incoming { own_wire: Some("reuters"), ..article(1, OIL, 0) });
        for id in 2..32 {
            let markings = collapser.admit(Incoming { credited: Some("reuters"), ..article(id, OIL, HOUR) });
            assert_eq!(markings, vec![Marking { article_id: id, wire_id: "reuters".into(), copy_of: Some(1) }]);
        }
    }

    #[test]
    fn the_first_credited_copy_stands_in_when_the_wires_own_article_is_missing() {
        let mut collapser = Collapser::new(48 * HOUR);
        let first = Incoming { credited: Some("afp"), ..article(1, OIL, 0) };
        assert_eq!(collapser.admit(first), vec![Marking { article_id: 1, wire_id: "afp".into(), copy_of: None }]);

        let second = Incoming { credited: Some("afp"), ..article(2, OIL, HOUR) };
        assert_eq!(collapser.admit(second), vec![Marking { article_id: 2, wire_id: "afp".into(), copy_of: Some(1) }]);
    }

    #[test]
    fn the_wires_own_article_takes_over_from_a_stand_in_when_it_arrives_later() {
        let mut collapser = Collapser::new(48 * HOUR);
        collapser.admit(Incoming { credited: Some("reuters"), ..article(1, OIL, 0) });
        collapser.admit(Incoming { credited: Some("reuters"), ..article(2, OIL, HOUR) });

        let own = Incoming { own_wire: Some("reuters"), ..article(3, OIL, 2 * HOUR) };
        assert_eq!(
            collapser.admit(own),
            vec![
                Marking { article_id: 1, wire_id: "reuters".into(), copy_of: Some(3) },
                Marking { article_id: 2, wire_id: "reuters".into(), copy_of: Some(3) },
            ]
        );
    }

    #[test]
    fn uncredited_copy_is_caught_by_its_headline() {
        let mut collapser = Collapser::new(48 * HOUR);
        collapser.admit(Incoming { own_wire: Some("reuters"), ..article(1, OIL, 0) });
        assert_eq!(
            collapser.admit(article(2, OIL, HOUR)),
            vec![Marking { article_id: 2, wire_id: "reuters".into(), copy_of: Some(1) }]
        );
    }

    #[test]
    fn uncredited_copy_seen_before_the_wires_own_article_is_claimed_when_it_arrives() {
        let mut collapser = Collapser::new(48 * HOUR);
        assert_eq!(collapser.admit(article(1, OIL, 0)), vec![]);
        let own = Incoming { own_wire: Some("ap"), ..article(2, OIL, HOUR) };
        assert_eq!(collapser.admit(own), vec![Marking { article_id: 1, wire_id: "ap".into(), copy_of: Some(2) }]);
    }

    #[test]
    fn a_sources_own_article_is_left_alone() {
        let mut collapser = Collapser::new(48 * HOUR);
        collapser.admit(Incoming { own_wire: Some("reuters"), ..article(1, OIL, 0) });
        assert_eq!(collapser.admit(article(2, "Oil prices fall for a third day on US supply glut", HOUR)), vec![]);
    }

    #[test]
    fn copy_credited_to_one_wire_does_not_collapse_into_another_wires_article() {
        let mut collapser = Collapser::new(48 * HOUR);
        collapser.admit(Incoming { own_wire: Some("reuters"), ..article(1, OIL, 0) });
        let copy = Incoming { credited: Some("afp"), ..article(2, OIL, HOUR) };
        assert_eq!(collapser.admit(copy), vec![Marking { article_id: 2, wire_id: "afp".into(), copy_of: None }]);
    }

    #[test]
    fn the_same_headline_outside_the_window_is_a_different_piece() {
        let mut collapser = Collapser::new(48 * HOUR);
        collapser.admit(Incoming { own_wire: Some("reuters"), ..article(1, OIL, 0) });
        assert_eq!(collapser.admit(article(2, OIL, 72 * HOUR)), vec![]);
    }
}
