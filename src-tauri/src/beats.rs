//! The nine Beats: the fixed subject areas Stories are filed under.

use crate::embed::Embedder;
use crate::grouping::cosine;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// A Beat as the interface shows it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Beat {
    pub id: &'static str,
    pub name: &'static str,
}

/// The Beats, in the order the interface lists them.
pub const BEATS: [Beat; 9] = [
    Beat { id: "geopolitics", name: "Geopolitics" },
    Beat { id: "conflicts", name: "Conflicts" },
    Beat { id: "military", name: "Military" },
    Beat { id: "ai", name: "AI" },
    Beat { id: "tech", name: "Tech" },
    Beat { id: "energy", name: "Energy" },
    Beat { id: "crypto", name: "Crypto" },
    Beat { id: "finance", name: "Finance" },
    Beat { id: "farming", name: "Farming" },
];

// --- Filing Stories under Beats ------------------------------------------
//
// Filing is automatic and runs on the user's machine with the grouping model
// (`docs/adr/0002`). The model is told what each Beat looks like by the
// example headlines in `beats.toml`; nothing here is trained.


/// The example headlines for each Beat, and for news that fits none.
#[derive(Debug, Clone)]
pub struct Examples {
    /// In the order of [`BEATS`].
    by_beat: Vec<Vec<String>>,
    off_beat: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExamplesFile {
    beat: Vec<BeatExamples>,
    off_beat: OffBeat,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BeatExamples {
    id: String,
    examples: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OffBeat {
    examples: Vec<String>,
}

impl Examples {
    /// The examples compiled into the app.
    pub fn bundled() -> Result<Self> {
        Self::parse(include_str!("../../beats.toml"))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let file: ExamplesFile = toml::from_str(text).context("the Beat examples are not valid TOML")?;
        if let Some(unknown) = file.beat.iter().find(|given| !BEATS.iter().any(|beat| beat.id == given.id)) {
            bail!("the Beat examples name an unknown Beat `{}`", unknown.id);
        }
        let mut by_beat = Vec::new();
        for beat in BEATS {
            let examples: Vec<String> =
                file.beat.iter().filter(|given| given.id == beat.id).flat_map(|given| given.examples.clone()).collect();
            if examples.is_empty() {
                bail!("the Beat examples have none for {}", beat.name);
            }
            by_beat.push(examples);
        }
        if file.off_beat.examples.is_empty() {
            bail!("the Beat examples have none under `off_beat`");
        }
        Ok(Self { by_beat, off_beat: file.off_beat.examples })
    }
}

/// The numbers that decide filing. Change them only against the output of
/// `examples/beats_report.rs` on real Articles.
#[derive(Debug, Clone, Copy)]
pub struct FilingRules {
    /// How alike a Story must be to a Beat's examples to be filed under it.
    pub file_at: f32,
    /// How far a Beat's likeness must stand above the likeness to off-Beat
    /// examples.
    pub over_off_beat: f32,
    /// A second Beat is added only if it is within this of the best one.
    pub near_best: f32,
    /// Likeness to a set of examples is the mean over this many closest ones.
    pub neighbours: usize,
}

impl Default for FilingRules {
    fn default() -> Self {
        Self { file_at: 0.20, over_off_beat: 0.05, near_best: 0.05, neighbours: 3 }
    }
}

/// How alike one Article is to each Beat's examples and to off-Beat ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Likeness {
    /// In the order of [`BEATS`].
    pub beats: [f32; BEATS.len()],
    pub off_beat: f32,
}

/// Files Stories under Beats.
pub struct Filer {
    by_beat: Vec<Vec<Vec<f32>>>,
    off_beat: Vec<Vec<f32>>,
    /// The mean of every example. All news reads somewhat alike to the model;
    /// taking this shared part away leaves what tells subjects apart.
    centre: Vec<f32>,
    rules: FilingRules,
}

impl Filer {
    pub fn new(examples: &Examples, embedder: &mut dyn Embedder, rules: FilingRules) -> Result<Self> {
        let mut by_beat: Vec<Vec<Vec<f32>>> =
            examples.by_beat.iter().map(|texts| embedder.embed(texts)).collect::<Result<_>>()?;
        let mut off_beat = embedder.embed(&examples.off_beat)?;

        // Each set of examples counts the same towards the centre, however
        // many examples it holds.
        let sets: Vec<&Vec<Vec<f32>>> = by_beat.iter().chain([&off_beat]).collect();
        let width = sets.iter().find_map(|set| set.first()).map_or(0, Vec::len);
        let mut centre = vec![0.0; width];
        for set in &sets {
            for example in set.iter() {
                for (total, value) in centre.iter_mut().zip(example) {
                    *total += value / (set.len() * sets.len()) as f32;
                }
            }
        }
        let recentre = |vector: &mut Vec<f32>| vector.iter_mut().zip(&centre).for_each(|(value, middle)| *value -= middle);
        by_beat.iter_mut().flatten().for_each(recentre);
        off_beat.iter_mut().for_each(recentre);
        Ok(Self { by_beat, off_beat, centre, rules })
    }

    pub fn likeness(&self, article: &[f32]) -> Likeness {
        let article: Vec<f32> = article.iter().zip(&self.centre).map(|(value, middle)| value - middle).collect();
        let mut beats = [0.0; BEATS.len()];
        for (slot, examples) in beats.iter_mut().zip(&self.by_beat) {
            *slot = self.likeness_to(&article, examples);
        }
        Likeness { beats, off_beat: self.likeness_to(&article, &self.off_beat) }
    }

    fn likeness_to(&self, article: &[f32], examples: &[Vec<f32>]) -> f32 {
        let mut scores: Vec<f32> = examples.iter().map(|example| cosine(article, example)).collect();
        scores.sort_by(|a, b| b.total_cmp(a));
        let closest = &scores[..self.rules.neighbours.clamp(1, scores.len())];
        closest.iter().sum::<f32>() / closest.len() as f32
    }

    /// A Story's likeness: the mean over its Articles.
    pub fn story_likeness<'a>(&self, articles: impl IntoIterator<Item = &'a [f32]>) -> Option<Likeness> {
        let mut sum = Likeness { beats: [0.0; BEATS.len()], off_beat: 0.0 };
        let mut count = 0.0;
        for article in articles {
            let likeness = self.likeness(article);
            for (total, value) in sum.beats.iter_mut().zip(likeness.beats) {
                *total += value;
            }
            sum.off_beat += likeness.off_beat;
            count += 1.0;
        }
        if count == 0.0 {
            return None;
        }
        sum.beats.iter_mut().for_each(|total| *total /= count);
        sum.off_beat /= count;
        Some(sum)
    }

    /// The Beats a Story with this likeness is filed under, best first. Empty
    /// when it fits none.
    pub fn beats_for(&self, likeness: &Likeness) -> Vec<&'static str> {
        let best = likeness.beats.iter().copied().fold(f32::MIN, f32::max);
        let mut fitting: Vec<(f32, &'static str)> = BEATS
            .iter()
            .zip(likeness.beats)
            .filter(|(_, score)| {
                *score >= self.rules.file_at
                    && *score >= likeness.off_beat + self.rules.over_off_beat
                    && *score >= best - self.rules.near_best
            })
            .map(|(beat, score)| (score, beat.id))
            .collect();
        fitting.sort_by(|a, b| b.0.total_cmp(&a.0));
        fitting.into_iter().map(|(_, id)| id).collect()
    }

    /// Files a Story from its Articles' vectors.
    pub fn file<'a>(&self, articles: impl IntoIterator<Item = &'a [f32]>) -> Vec<&'static str> {
        self.story_likeness(articles).map_or(Vec::new(), |likeness| self.beats_for(&likeness))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives each known word its own direction, so likeness is word overlap.
    struct ByWord(Vec<&'static str>);

    impl Embedder for ByWord {
        fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            Ok(texts.iter().map(|text| self.0.iter().map(|word| text.contains(word) as u8 as f32).collect()).collect())
        }
    }

    fn examples() -> Examples {
        let mut by_beat = vec![vec!["filler".to_string()]; BEATS.len()];
        by_beat[BEATS.iter().position(|beat| beat.id == "energy").unwrap()] = vec!["oil price".into(), "gas pipeline".into()];
        by_beat[BEATS.iter().position(|beat| beat.id == "finance").unwrap()] = vec!["oil shares".into(), "bank rates".into()];
        Examples { by_beat, off_beat: vec!["football match".into(), "film premiere".into()] }
    }

    fn filer(rules: FilingRules) -> (Filer, ByWord) {
        let mut embedder = ByWord(vec!["oil", "price", "gas", "pipeline", "shares", "bank", "rates", "football", "match", "film", "premiere", "filler"]);
        (Filer::new(&examples(), &mut embedder, rules).unwrap(), embedder)
    }

    fn rules() -> FilingRules {
        FilingRules { file_at: 0.3, over_off_beat: 0.1, near_best: 0.1, neighbours: 1 }
    }

    fn file(texts: &[&str], rules: FilingRules) -> Vec<&'static str> {
        let (filer, mut embedder) = filer(rules);
        let vectors = embedder.embed(&texts.iter().map(|text| text.to_string()).collect::<Vec<_>>()).unwrap();
        filer.file(vectors.iter().map(Vec::as_slice))
    }

    #[test]
    fn the_bundled_examples_cover_every_beat() {
        let examples = Examples::bundled().expect("beats.toml should load");
        assert_eq!(examples.by_beat.len(), BEATS.len());
        assert!(examples.by_beat.iter().all(|examples| examples.len() >= 10));
    }

    #[test]
    fn examples_for_an_unknown_beat_are_rejected() {
        let error = Examples::parse("[[beat]]\nid = \"gardening\"\nexamples = [\"x\"]\n[off_beat]\nexamples = [\"y\"]").unwrap_err();
        assert!(error.to_string().contains("unknown Beat"), "{error}");
    }

    #[test]
    fn a_story_is_filed_under_the_beat_whose_examples_it_reads_like() {
        assert_eq!(file(&["gas pipeline"], rules()), ["energy"]);
        assert_eq!(file(&["bank rates"], rules()), ["finance"]);
    }

    #[test]
    fn a_story_that_reads_like_off_beat_news_is_filed_nowhere() {
        assert!(file(&["football match"], rules()).is_empty());
        assert!(file(&["film premiere"], rules()).is_empty());
    }

    #[test]
    fn a_story_can_sit_in_two_beats_best_first() {
        // One Article reads like Energy, one shares a word with each Beat.
        let beats = file(&["oil price", "oil shares"], rules());
        assert_eq!(beats.len(), 2, "{beats:?}");
        // With no room for a second Beat, only the best is kept.
        let only_best = file(&["oil price", "oil price", "oil shares"], FilingRules { near_best: 0.0, ..rules() });
        assert_eq!(only_best, ["energy"]);
    }

    #[test]
    fn a_story_with_no_articles_is_filed_nowhere() {
        assert!(file(&[], rules()).is_empty());
    }
}
